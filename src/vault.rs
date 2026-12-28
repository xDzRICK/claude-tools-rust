use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use crypto_box::{PublicKey, SecretKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{extra, manager};

const MAGIC: &[u8; 8] = b"CMCOFRE1";
const CHUNK: usize = 1 << 20;
const MIN_PASSWORD: usize = 10;
const WRONG: &str = "Senha errada.";
const REPARSE: u32 = 0x400;

static WORK: Mutex<()> = Mutex::new(());

fn exclusive() -> MutexGuard<'static, ()> {
    WORK.lock().unwrap_or_else(|p| p.into_inner())
}

fn root() -> PathBuf {
    manager::home().join(".cofre-claude")
}

fn part(name: &str, suffix: &str) -> PathBuf {
    root().join(format!("{}.{}", name, suffix))
}

fn vault_file(name: &str) -> PathBuf {
    part(name, "cofre")
}

fn profile_dir(name: &str) -> PathBuf {
    manager::home().join(name)
}

pub fn is_locked(name: &str) -> bool {
    vault_file(name).is_file()
}

pub fn is_protected(name: &str) -> bool {
    part(name, "chave").is_file()
}

fn names_with(suffix: &str) -> Vec<String> {
    let ending = format!(".{}", suffix);
    let mut names: Vec<String> = fs::read_dir(root())
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(&ending).map(|n| n.to_string()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub fn locked_names() -> Vec<String> {
    names_with("cofre")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(value: &Value) -> Result<Vec<u8>, String> {
    let text = value.as_str().ok_or("Arquivo de chave inválido.")?;
    if text.len() % 2 != 0 || !text.is_ascii() {
        return Err("Arquivo de chave inválido.".to_string());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "Arquivo de chave inválido.".to_string()))
        .collect()
}

fn unhex32(value: &Value) -> Result<[u8; 32], String> {
    unhex(value)?.try_into().map_err(|_| "Arquivo de chave inválido.".to_string())
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn generate_password() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let limit = 256 - 256 % LETTERS.len();
    let mut out = String::new();
    while out.len() < 29 {
        if out.len() % 6 == 5 {
            out.push('-');
        }
        let byte = random::<1>()[0] as usize;
        if byte < limit {
            out.push(LETTERS[byte % LETTERS.len()] as char);
        }
    }
    out
}

fn derive(password: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let params = Params::new(65536, 3, 1, Some(32)).map_err(|e| e.to_string())?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| e.to_string())?;
    Ok(key)
}

fn check_new(password: &str, repeat: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("A senha precisa ter pelo menos {} caracteres.", MIN_PASSWORD));
    }
    if password != repeat {
        return Err("As duas senhas estão diferentes.".to_string());
    }
    Ok(())
}

fn wrap_secret(meta: &mut Value, secret: &SecretKey, password: &str) -> Result<(), String> {
    let salt = random::<16>();
    let nonce = random::<24>();
    let cipher = XChaCha20Poly1305::new(&derive(password, &salt)?.into());
    let wrapped = cipher.encrypt(XNonce::from_slice(&nonce), secret.to_bytes().as_slice()).map_err(|_| "Falha ao criptografar.")?;
    meta["salt"] = json!(hex(&salt));
    meta["nonce"] = json!(hex(&nonce));
    meta["secret"] = json!(hex(&wrapped));
    meta["public"] = json!(hex(secret.public_key().as_bytes()));
    Ok(())
}

fn open_secret(meta: &Value, password: &str) -> Result<SecretKey, String> {
    let nonce = unhex(&meta["nonce"])?;
    if nonce.len() != 24 {
        return Err("Arquivo de chave inválido.".to_string());
    }
    let cipher = XChaCha20Poly1305::new(&derive(password, &unhex(&meta["salt"])?)?.into());
    let secret = cipher.decrypt(XNonce::from_slice(&nonce), unhex(&meta["secret"])?.as_slice()).map_err(|_| WRONG)?;
    let secret: [u8; 32] = secret.try_into().map_err(|_| WRONG)?;
    Ok(SecretKey::from(secret))
}

fn save_meta(name: &str, meta: &Value) -> Result<(), String> {
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    manager::write_json(&part(name, "chave"), meta)
}

fn read_header(reader: &mut impl Read) -> Result<(Value, Vec<u8>), String> {
    let bad = |_| "O cofre está danificado.".to_string();
    let mut magic = [0u8; 8];
    reader.read_exact(&mut magic).map_err(bad)?;
    if &magic != MAGIC {
        return Err("O cofre está danificado.".to_string());
    }
    let mut parts = Vec::new();
    for _ in 0..2 {
        let mut size = [0u8; 4];
        reader.read_exact(&mut size).map_err(bad)?;
        let size = u32::from_le_bytes(size) as usize;
        if size > 65536 {
            return Err("O cofre está danificado.".to_string());
        }
        let mut data = vec![0u8; size];
        reader.read_exact(&mut data).map_err(bad)?;
        parts.push(data);
    }
    let sealed = parts.pop().unwrap_or_default();
    let meta = serde_json::from_slice(&parts.pop().unwrap_or_default()).map_err(|_| "O cofre está danificado.".to_string())?;
    Ok((meta, sealed))
}

fn read_meta(name: &str) -> Result<Value, String> {
    let path = part(name, "chave");
    if path.is_file() {
        return manager::read_json(&path);
    }
    if is_locked(name) {
        let mut file = File::open(vault_file(name)).map_err(|e| e.to_string())?;
        return Ok(read_header(&mut file)?.0);
    }
    Err("Esta conta ainda não tem senha.".to_string())
}

fn chunk_nonce(counter: u64, last: bool) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&counter.to_le_bytes());
    nonce[8] = last as u8;
    nonce
}

struct Sealer<W: Write> {
    out: W,
    cipher: XChaCha20Poly1305,
    buffer: Vec<u8>,
    counter: u64,
    hash: Sha256,
}

impl<W: Write> Sealer<W> {
    fn new(out: W, key: &[u8; 32]) -> Self {
        Self { out, cipher: XChaCha20Poly1305::new(key.into()), buffer: Vec::with_capacity(CHUNK), counter: 0, hash: Sha256::new() }
    }

    fn emit(&mut self, last: bool) -> io::Result<()> {
        let nonce = chunk_nonce(self.counter, last);
        let data = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &self.buffer, aad: MAGIC })
            .map_err(|_| io::Error::other("falha ao criptografar"))?;
        self.out.write_all(&[last as u8])?;
        self.out.write_all(&(data.len() as u32).to_le_bytes())?;
        self.out.write_all(&data)?;
        self.counter += 1;
        self.buffer.clear();
        Ok(())
    }

    fn finish(mut self) -> io::Result<(W, Vec<u8>)> {
        self.emit(true)?;
        self.out.flush()?;
        Ok((self.out, self.hash.finalize().to_vec()))
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buffer.len() == CHUNK {
            self.emit(false)?;
        }
        let take = data.len().min(CHUNK - self.buffer.len());
        self.buffer.extend_from_slice(&data[..take]);
        self.hash.update(&data[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Opener<R: Read> {
    input: R,
    cipher: XChaCha20Poly1305,
    buffer: Vec<u8>,
    position: usize,
    counter: u64,
    done: bool,
    hash: Sha256,
}

impl<R: Read> Opener<R> {
    fn new(input: R, key: &[u8; 32]) -> Self {
        Self { input, cipher: XChaCha20Poly1305::new(key.into()), buffer: Vec::new(), position: 0, counter: 0, done: false, hash: Sha256::new() }
    }

    fn finish(mut self) -> io::Result<Vec<u8>> {
        io::copy(&mut self, &mut io::sink())?;
        if self.input.read(&mut [0u8; 1])? != 0 {
            return Err(io::Error::other("o cofre está danificado"));
        }
        Ok(self.hash.finalize().to_vec())
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.position == self.buffer.len() {
            if self.done {
                return Ok(0);
            }
            let mut head = [0u8; 5];
            self.input.read_exact(&mut head)?;
            let size = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
            if head[0] > 1 || size > CHUNK + 16 {
                return Err(io::Error::other("o cofre está danificado"));
            }
            let mut data = vec![0u8; size];
            self.input.read_exact(&mut data)?;
            let nonce = chunk_nonce(self.counter, head[0] == 1);
            self.buffer = self
                .cipher
                .decrypt(XNonce::from_slice(&nonce), Payload { msg: &data, aad: MAGIC })
                .map_err(|_| io::Error::other("o cofre está danificado"))?;
            self.hash.update(&self.buffer);
            self.position = 0;
            self.counter += 1;
            self.done = head[0] == 1;
        }
        let take = out.len().min(self.buffer.len() - self.position);
        out[..take].copy_from_slice(&self.buffer[self.position..self.position + take]);
        self.position += take;
        Ok(take)
    }
}

pub fn is_link(path: &Path) -> Result<bool, String> {
    fs::symlink_metadata(path).map(|m| m.file_attributes() & REPARSE != 0).map_err(|e| e.to_string())
}

pub fn seal_folder(name: &str, source: &Path, target: &Path) -> Result<(), String> {
    let partial = target.with_extension("parcial");
    pack(source, &partial, &read_meta(name)?).and_then(|_| fs::rename(&partial, target).map_err(|e| e.to_string())).inspect_err(|_| {
        let _ = fs::remove_file(&partial);
    })
}

pub fn open_folder(name: &str, password: &str, file: &Path, target: &Path) -> Result<(), String> {
    unpack(file, &open_secret(&read_meta(name)?, password)?, target)
}

fn inventory(directory: &Path) -> Result<(u64, u64), String> {
    let (mut files, mut bytes) = (0, 0);
    for entry in walkdir::WalkDir::new(directory) {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if meta.file_attributes() & REPARSE != 0 {
            return Err(format!("A conta tem um atalho de pasta que não dá para guardar: {}. Nada foi alterado.", entry.path().display()));
        }
        if meta.is_file() {
            files += 1;
            bytes += meta.len();
        }
    }
    Ok((files, bytes))
}

fn pack(source: &Path, target: &Path, meta: &Value) -> Result<(), String> {
    let fail = |e: io::Error| format!("Não consegui criar o cofre: {}", e);
    let expected = inventory(source)?;
    let key = random::<32>();
    let sealed = PublicKey::from(unhex32(&meta["public"])?).seal(&mut OsRng, &key).map_err(|_| "Falha ao criptografar.")?;
    let header = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
    let mut out = BufWriter::new(File::create(target).map_err(fail)?);
    out.write_all(MAGIC).map_err(fail)?;
    for data in [&header, &sealed] {
        out.write_all(&(data.len() as u32).to_le_bytes()).map_err(fail)?;
        out.write_all(data).map_err(fail)?;
    }
    let mut archive = tar::Builder::new(Sealer::new(out, &key));
    archive.follow_symlinks(false);
    archive.append_dir_all("conta", source).map_err(fail)?;
    let (out, written) = archive.into_inner().map_err(fail)?.finish().map_err(fail)?;
    out.into_inner().map_err(|e| fail(e.into_error()))?.sync_all().map_err(fail)?;

    let mut file = BufReader::new(File::open(target).map_err(fail)?);
    read_header(&mut file)?;
    let mut check = tar::Archive::new(Opener::new(file, &key));
    let (mut files, mut bytes) = (0, 0);
    for entry in check.entries().map_err(fail)? {
        let entry = entry.map_err(fail)?;
        if entry.header().entry_type().is_file() {
            files += 1;
            bytes += entry.size();
        }
    }
    if check.into_inner().finish().map_err(fail)? != written || (files, bytes) != expected {
        return Err("A conferência do cofre falhou.".to_string());
    }
    Ok(())
}

fn unpack(source: &Path, secret: &SecretKey, target: &Path) -> Result<(), String> {
    let fail = |e: io::Error| format!("Não consegui abrir o cofre: {}. Ele continua guardado.", e);
    let mut file = BufReader::new(File::open(source).map_err(fail)?);
    let (_, sealed) = read_header(&mut file)?;
    let key: [u8; 32] = secret.unseal(&sealed).ok().and_then(|k| k.try_into().ok()).ok_or("Esta senha não abre este cofre.")?;
    let mut archive = tar::Archive::new(Opener::new(file, &key));
    archive.unpack(target).map_err(fail)?;
    archive.into_inner().finish().map_err(fail)?;
    if !target.join("conta").is_dir() {
        return Err("O cofre está danificado.".to_string());
    }
    Ok(())
}

fn set_t3(name: &str, enable: Option<&[String]>) -> Result<Vec<String>, String> {
    let path = manager::settings_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut data = manager::read_json(&path)?;
    let mut changed = Vec::new();
    if let Some(instances) = data.get_mut("providerInstances").and_then(|v| v.as_object_mut()) {
        for (key, entry) in instances.iter_mut() {
            let wanted = match enable {
                Some(keys) => keys.contains(key),
                None => {
                    entry["driver"] == json!("claudeAgent")
                        && manager::same_path(&manager::t3_home(entry), &profile_dir(name))
                        && entry["enabled"] != json!(false)
                }
            };
            if wanted {
                entry["enabled"] = json!(enable.is_some());
                changed.push(key.clone());
            }
        }
    }
    if !changed.is_empty() {
        manager::backup_file(&path, "backup")?;
        manager::write_json(&path, &data)?;
    }
    Ok(changed)
}

fn profile_name(profile: &Path) -> Result<String, String> {
    let name = profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if manager::is_default(profile) {
        return Err("A conta padrão (.claude) não pode ser trancada, porque o Claude e o T3 Code usam essa pasta o tempo todo. Use uma conta criada pelo programa.".to_string());
    }
    if !manager::same_path(profile, &profile_dir(&name)) {
        return Err("Só dá para trancar contas que ficam na sua pasta de usuário.".to_string());
    }
    Ok(name)
}

fn known(name: &str) -> Result<(), String> {
    if name.starts_with(".claude-") && !name.contains(['/', '\\', ':']) && (is_protected(name) || is_locked(name)) {
        Ok(())
    } else {
        Err("Esta conta ainda não tem senha.".to_string())
    }
}

pub fn protect(profile: &Path, password: &str, repeat: &str) -> Result<(), String> {
    let _work = exclusive();
    let name = profile_name(profile)?;
    if is_protected(&name) {
        return Err("Esta conta já tem senha.".to_string());
    }
    check_new(password, repeat)?;
    let mut meta = json!({"version": 1, "lockOnClose": false, "t3": []});
    wrap_secret(&mut meta, &SecretKey::generate(&mut OsRng), password)?;
    open_secret(&meta, password)?;
    save_meta(&name, &meta)
}

pub fn change_password(name: &str, old: &str, password: &str, repeat: &str) -> Result<(), String> {
    let _work = exclusive();
    known(name)?;
    let mut meta = read_meta(name)?;
    let secret = open_secret(&meta, old)?;
    check_new(password, repeat)?;
    wrap_secret(&mut meta, &secret, password)?;
    open_secret(&meta, password)?;
    save_meta(name, &meta)
}

pub fn remove_password(name: &str, password: &str) -> Result<(), String> {
    let _work = exclusive();
    known(name)?;
    if is_locked(name) {
        return Err("Abra a conta antes de tirar a senha.".to_string());
    }
    if extra::has_sealed_copies(name) {
        return Err("Esta conta tem cópias criptografadas com a senha. Apague as cópias na aba Limpeza antes de tirar a senha.".to_string());
    }
    open_secret(&read_meta(name)?, password)?;
    fs::remove_file(part(name, "chave")).map_err(|e| e.to_string())
}

pub fn lock_on_close(name: &str) -> bool {
    is_protected(name) && read_meta(name).map(|m| m["lockOnClose"] == json!(true)).unwrap_or(false)
}

pub fn set_lock_on_close(name: &str, on: bool) -> Result<(), String> {
    let _work = exclusive();
    known(name)?;
    let mut meta = read_meta(name)?;
    meta["lockOnClose"] = json!(on);
    save_meta(name, &meta)
}

pub fn lock(profile: &Path) -> Result<Option<String>, String> {
    let _work = exclusive();
    let name = profile_name(profile)?;
    if is_locked(&name) {
        return Err("Esta conta já está trancada.".to_string());
    }
    if !is_protected(&name) {
        return Err("Crie uma senha antes de trancar.".to_string());
    }
    let mut meta = read_meta(&name)?;
    if manager::in_use(profile, None) {
        return Err(format!("O Claude está aberto em {}. Feche-o antes de trancar. Nada foi alterado.", name));
    }
    let staging = part(&name, "trancando");
    if staging.exists() {
        return Err("Uma operação anterior não terminou. Feche e abra o programa.".to_string());
    }
    extra::seal_copies(&name).map_err(|e| format!("Não consegui proteger as cópias desta conta: {}. A conta continua aberta.", e))?;
    let mut warning = None;
    match set_t3(&name, None) {
        Ok(keys) => meta["t3"] = json!(keys),
        Err(e) => warning = Some(format!("Não consegui desligar a conta no T3 Code: {}", e)),
    }
    save_meta(&name, &meta)?;
    let undo_t3 = || {
        let keys: Vec<String> = string_list(&meta["t3"]);
        let _ = set_t3(&name, Some(&keys));
    };
    if fs::rename(profile, &staging).is_err() {
        undo_t3();
        return Err(format!("Algum programa está usando {}. Feche o T3 Code e tente de novo. Nada foi alterado.", name));
    }
    let temporary = part(&name, "novo");
    let packed = pack(&staging, &temporary, &meta).and_then(|_| fs::rename(&temporary, vault_file(&name)).map_err(|e| e.to_string()));
    if let Err(e) = packed {
        let _ = fs::remove_file(&temporary);
        let restored = fs::rename(&staging, profile);
        undo_t3();
        return Err(match restored {
            Ok(()) => format!("{} A conta continua aberta e intacta.", e),
            Err(_) => format!("{} Os arquivos estão intactos em {}.", e, staging.display()),
        });
    }
    if manager::remove_item(&staging).is_err() {
        warning = Some(format!("A conta foi trancada, mas sobraram arquivos abertos em {}. Feche e abra o programa para apagar.", staging.display()));
    }
    Ok(warning)
}

fn string_list(value: &Value) -> Vec<String> {
    value.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect()).unwrap_or_default()
}

pub fn unlock(name: &str, password: &str) -> Result<Option<String>, String> {
    let _work = exclusive();
    known(name)?;
    if !is_locked(name) {
        return Err("Esta conta já está aberta.".to_string());
    }
    let meta = read_meta(name)?;
    let secret = open_secret(&meta, password)?;
    let opening = part(name, "abrindo");
    if opening.exists() {
        manager::remove_item(&opening).map_err(|e| e.to_string())?;
    }
    if let Err(e) = unpack(&vault_file(name), &secret, &opening) {
        let _ = manager::remove_item(&opening);
        return Err(e);
    }
    let profile = profile_dir(name);
    let mut warning = None;
    if profile.exists() {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let aside = part(name, &format!("sobra-{}", stamp));
        fs::rename(&profile, &aside).map_err(|_| {
            let _ = manager::remove_item(&opening);
            format!("Já existe uma pasta {} em uso. Feche o T3 Code e tente de novo.", name)
        })?;
        warning = Some(format!("Havia uma pasta criada enquanto a conta estava trancada. Ela foi guardada em {}.", aside.display()));
    }
    let opened = part(name, "aberto");
    fs::rename(vault_file(name), &opened).map_err(|e| e.to_string())?;
    if let Err(e) = fs::rename(opening.join("conta"), &profile) {
        let _ = fs::rename(&opened, vault_file(name));
        return Err(format!("Não consegui colocar a conta no lugar: {}. Ela continua trancada.", e));
    }
    let _ = fs::remove_file(&opened);
    let _ = manager::remove_item(&opening);
    if !is_protected(name) {
        save_meta(name, &meta)?;
    }
    if let Err(e) = set_t3(name, Some(&string_list(&meta["t3"]))) {
        warning = Some(format!("A conta abriu, mas não consegui religar no T3 Code: {}", e));
    }
    Ok(warning)
}

pub fn lock_many(only_marked: bool) -> HashMap<String, Result<Option<String>, String>> {
    names_with("chave")
        .into_iter()
        .filter(|name| !is_locked(name) && profile_dir(name).is_dir() && (!only_marked || lock_on_close(name)))
        .map(|name| {
            let result = lock(&profile_dir(&name));
            (name, result)
        })
        .collect()
}

pub fn wait_idle() {
    drop(exclusive());
}

pub fn recover() {
    let _work = exclusive();
    for name in names_with("novo") {
        let _ = fs::remove_file(part(&name, "novo"));
    }
    for name in names_with("aberto") {
        let opened = part(&name, "aberto");
        let ready = part(&name, "abrindo").join("conta");
        let profile = profile_dir(&name);
        if !ready.is_dir() && profile.is_dir() {
            let _ = fs::remove_file(&opened);
        } else if ready.is_dir() && !profile.exists() && fs::rename(&ready, &profile).is_ok() {
            let _ = fs::remove_file(&opened);
        } else if !is_locked(&name) {
            let _ = fs::rename(&opened, vault_file(&name));
        }
    }
    for name in names_with("abrindo") {
        let _ = manager::remove_item(&part(&name, "abrindo"));
    }
    for name in names_with("trancando") {
        let staging = part(&name, "trancando");
        if is_locked(&name) {
            let _ = manager::remove_item(&staging);
        } else if !profile_dir(&name).exists() && fs::rename(&staging, profile_dir(&name)).is_ok() {
            if let Ok(meta) = read_meta(&name) {
                let _ = set_t3(&name, Some(&string_list(&meta["t3"])));
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn run(home: &Path) {
        let name = ".claude-cofre9";
        let profile = home.join(name);
        fs::create_dir_all(profile.join("a").join("vazia")).unwrap();
        let big: Vec<u8> = (0..CHUNK * 2 + 77).map(|i| (i * 31 % 251) as u8).collect();
        fs::write(profile.join("grande.bin"), &big).unwrap();
        fs::write(profile.join("exato.bin"), vec![7u8; CHUNK]).unwrap();
        fs::write(profile.join("a").join("ação é.txt"), "segredo-visivel").unwrap();
        let mut long = profile.join("p");
        for _ in 0..6 {
            long = long.join("n".repeat(45));
        }
        fs::create_dir_all(&long).unwrap();
        fs::write(long.join("fim.txt"), "longo").unwrap();
        let fixed = profile.join("fixo.txt");
        fs::write(&fixed, "x").unwrap();
        let mut perms = fs::metadata(&fixed).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&fixed, perms).unwrap();
        let t3 = manager::settings_path();
        let on = json!({"outro": 1, "providerInstances": {"c9": {"driver": "claudeAgent", "enabled": true, "config": {"homePath": profile.to_string_lossy()}}, "x": {"driver": "codex", "enabled": true}}});
        manager::write_json(&t3, &on).unwrap();
        let hash = manager::tree_hash(&profile);

        let password = generate_password();
        assert_eq!(password.len(), 29);
        assert_ne!(password, generate_password());
        assert!(lock(&profile).is_err());
        assert!(protect(&profile, "curta", "curta").is_err());
        assert!(protect(&profile, &password, "outra coisa").is_err());
        assert!(protect(&home.join(".claude"), &password, &password).is_err());
        protect(&profile, &password, &password).unwrap();
        assert!(protect(&profile, &password, &password).is_err());

        let held = File::open(profile.join("grande.bin")).unwrap();
        assert!(lock(&profile).is_err());
        assert_eq!(manager::tree_hash(&profile), hash);
        assert_eq!(manager::read_json(&t3).unwrap(), on);
        drop(held);

        assert_eq!(lock(&profile).unwrap(), None);
        assert!(!profile.exists() && is_locked(name));
        assert_eq!(manager::read_json(&t3).unwrap()["providerInstances"]["c9"]["enabled"], json!(false));
        assert_eq!(manager::read_json(&t3).unwrap()["providerInstances"]["x"]["enabled"], json!(true));
        let raw = fs::read(vault_file(name)).unwrap();
        assert!(!raw.windows(15).any(|w| w == b"segredo-visivel"));
        assert_eq!(fs::read_dir(root()).unwrap().count(), 2);
        assert!(!manager::discover_profiles().unwrap().contains(&profile));

        assert_eq!(unlock(name, "senha errada aqui").unwrap_err(), WRONG);
        assert!(is_locked(name) && !profile.exists());
        for position in [raw.len() / 2, raw.len() - 3] {
            let mut broken = raw.clone();
            broken[position] ^= 1;
            fs::write(vault_file(name), &broken).unwrap();
            assert!(unlock(name, &password).is_err());
            assert!(!profile.exists());
        }
        fs::write(vault_file(name), &raw[..raw.len() - 40]).unwrap();
        assert!(unlock(name, &password).is_err());
        fs::write(vault_file(name), &raw).unwrap();

        let second = generate_password();
        assert!(change_password(name, "nao e essa aqui", &second, &second).is_err());
        change_password(name, &password, &second, &second).unwrap();
        assert!(unlock(name, &password).is_err());
        fs::create_dir(&profile).unwrap();
        assert!(!manager::discover_profiles().unwrap().contains(&profile));
        assert!(unlock(name, &second).unwrap().is_some());
        assert_eq!(manager::tree_hash(&profile), hash);
        assert!(profile.join("a").join("vazia").is_dir());
        assert!(!is_locked(name));
        assert_eq!(manager::read_json(&t3).unwrap(), on);

        fs::rename(&profile, part(name, "trancando")).unwrap();
        fs::write(part(name, "novo"), "metade").unwrap();
        recover();
        assert_eq!(manager::tree_hash(&profile), hash);
        assert!(!part(name, "novo").exists());

        set_lock_on_close(name, true).unwrap();
        assert!(lock_many(true).remove(name).unwrap().is_ok());
        fs::create_dir_all(part(name, "abrindo").join("conta")).unwrap();
        recover();
        assert!(is_locked(name) && !part(name, "abrindo").exists());
        fs::remove_file(part(name, "chave")).unwrap();
        assert_eq!(unlock(name, &second).unwrap(), None);
        assert_eq!(manager::tree_hash(&profile), hash);
        assert!(is_protected(name));

        assert!(remove_password(name, "nao e essa aqui").is_err());
        remove_password(name, &second).unwrap();
        assert!(!is_protected(name));
    }
}
