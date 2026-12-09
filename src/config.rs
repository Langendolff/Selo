//! Caminhos, configuração e credenciais.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Cliente HTTPS para a internet (fotos dos remetentes, loja da Steam), com tempo curto.
pub static WEB: LazyLock<ureq::Agent> = LazyLock::new(|| {
    let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(3)).timeout(Duration::from_secs(8));
    if let Ok(tls) = native_tls::TlsConnector::new() {
        b = b.tls_connector(Arc::new(tls));
    }
    b.build()
});

/// Pasta dos dados: memoria.db, config.json, resumos/.
/// `SELO_DIR` (ou o antigo `ESCANINHO_DIR`) troca o lugar; o padrão é ~/.local/share/selo.
/// A pasta do tempo em que o projeto se chamava Escaninho é renomeada na primeira vez;
/// se não der para renomear, ela continua valendo.
pub fn dir_dados() -> PathBuf {
    if let Some(d) = std::env::var_os("SELO_DIR").or_else(|| std::env::var_os("ESCANINHO_DIR")) {
        return PathBuf::from(d);
    }
    let novo = casa().join(".local/share/selo");
    let antigo = casa().join(".local/share/escaninho");
    if !novo.exists() && antigo.is_dir() && std::fs::rename(&antigo, &novo).is_err() {
        return antigo;
    }
    novo
}

fn casa() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn arquivo_banco() -> PathBuf {
    dir_dados().join("memoria.db")
}

pub fn dir_resumos() -> PathBuf {
    dir_dados().join("resumos")
}

fn arquivo_config() -> PathBuf {
    dir_dados().join("config.json")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modo {
    Simulacao,
    Executar,
}

impl Modo {
    pub fn nome(self) -> &'static str {
        match self {
            Modo::Simulacao => "simulacao",
            Modo::Executar => "executar",
        }
    }
    pub fn de(s: &str) -> Option<Self> {
        match s {
            "simulacao" => Some(Modo::Simulacao),
            "executar" => Some(Modo::Executar),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub modo: Modo,
    pub modelo_triagem: String,
    pub modelo_resumo: String,
    /// Modelo para escrever emails; vazio usa o da triagem.
    pub modelo_escrita: String,
    pub dias: u32,
    pub limite: usize,
    pub confianca_lixeira: f64,
    /// Seu nome como aparece no email enviado; o primeiro nome entra nos pedidos à IA.
    pub nome_remetente: String,
    /// Uma ou duas frases sobre você (trabalho, estudos, projetos), para a IA entender o seu correio.
    pub perfil: String,
    /// Domínios que você já sabe onde vão: categoria → domínios separados por espaço.
    pub dominios: BTreeMap<String, String>,
    /// Categorias que a IA sozinha nunca manda para a lixeira (só regra sua pode).
    pub protegidas: Vec<String>,
    pub ollama: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            modo: Modo::Simulacao,
            modelo_triagem: modelo_pela_memoria().into(),
            modelo_resumo: modelo_pela_memoria().into(),
            modelo_escrita: String::new(),
            dias: 3,
            limite: 150,
            confianca_lixeira: 0.85,
            nome_remetente: String::new(),
            perfil: String::new(),
            dominios: BTreeMap::new(),
            protegidas: ["Pessoal", "Trabalho e estudos", "Projetos", "Finanças"].map(String::from).to_vec(),
            ollama: "http://localhost:11434".into(),
        }
    }
}

impl Config {
    pub fn carregar() -> Result<Self> {
        let p = arquivo_config();
        if !p.exists() {
            return Ok(Config::default());
        }
        let t = std::fs::read_to_string(&p)?;
        serde_json::from_str(&t).with_context(|| format!("config inválida em {}", p.display()))
    }

    pub fn salvar(&self) -> Result<()> {
        std::fs::create_dir_all(dir_dados())?;
        std::fs::write(arquivo_config(), serde_json::to_string_pretty(self)? + "\n")?;
        Ok(())
    }

    pub fn modelo_escrita(&self) -> &str {
        if self.modelo_escrita.is_empty() { &self.modelo_triagem } else { &self.modelo_escrita }
    }

    /// Como a IA chama o dono da caixa: o primeiro nome, ou "o usuário" se não houver.
    pub fn nome_curto(&self) -> String {
        self.nome_remetente.split_whitespace().next().unwrap_or("o usuário").to_string()
    }

    /// O perfil pronto para entrar num prompt (vazio se não houver).
    pub fn perfil_prompt(&self) -> String {
        let p = self.perfil.trim();
        if p.is_empty() { String::new() } else { format!("Sobre {}: {p}\n", self.nome_curto()) }
    }

    /// A categoria que você deu ao domínio em `dominios`, se deu.
    pub fn categoria_do_dominio(&self, base: &str) -> Option<String> {
        self.dominios
            .iter()
            .find(|(_, doms)| doms.split_whitespace().any(|d| d.trim_start_matches('@').eq_ignore_ascii_case(base)))
            .map(|(c, _)| c.clone())
    }

    pub fn protegida(&self, categoria: &str) -> bool {
        self.protegidas.iter().any(|p| categoria == p || categoria.starts_with(&format!("{p}/")))
    }
}

/// Modelo padrão pelo tamanho da memória: o 8b pede uns 7 GB, o 4b uns 3,5 GB.
/// Sem /proc/meminfo (fora do Linux) fica o 4b, que roda em quase tudo.
pub fn modelo_pela_memoria() -> &'static str {
    match memoria_gb() {
        Some(gb) if gb >= 14.0 => "qwen3:8b",
        Some(gb) if gb < 7.0 => "qwen3:1.7b",
        _ => "qwen3:4b",
    }
}

fn memoria_gb() -> Option<f64> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: f64 = t.lines().find(|l| l.starts_with("MemTotal:"))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0 / 1024.0)
}

/// Usuário e senha de app do Gmail: duas linhas em
/// ~/.config/selo/credentials (ou nos lugares antigos, ~/.config/escaninho/ e ~/.config/gmail-cleanup/).
pub fn credenciais() -> Result<(String, String)> {
    let candidatos = [
        casa().join(".config/selo/credentials"),
        casa().join(".config/escaninho/credentials"),
        casa().join(".config/gmail-cleanup/credentials"),
    ];
    let Some(p) = candidatos.iter().find(|p| p.exists()) else {
        bail!("sem credenciais: crie ~/.config/selo/credentials (email na 1ª linha, senha de app na 2ª)");
    };
    let t = std::fs::read_to_string(p)?;
    let mut l = t.lines();
    let usuario = l.next().unwrap_or("").trim().to_string();
    let senha = l.next().unwrap_or("").trim().replace(' ', "");
    if usuario.is_empty() || senha.is_empty() {
        bail!("credenciais incompletas em {}", p.display());
    }
    Ok((usuario, senha))
}

pub fn tem_credenciais() -> bool {
    credenciais().is_ok()
}

/// Grava email e senha de app em ~/.config/selo/credentials, legível só por você.
pub fn salvar_credenciais(usuario: &str, senha: &str) -> Result<()> {
    let p = casa().join(".config/selo/credentials");
    std::fs::create_dir_all(p.parent().expect("caminho com pasta"))?;
    let conteudo = format!("{}\n{}\n", usuario.trim(), senha.trim().replace(' ', ""));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p)?;
        f.write_all(conteudo.as_bytes())?;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    std::fs::write(&p, conteudo)?;
    Ok(())
}

pub fn conectar() -> Result<crate::imap::Imap> {
    let (u, s) = credenciais()?;
    crate::imap::Imap::conectar(&u, &s)
}

/// Data e hora local no formato que o banco usa (ISO, sem fuso).
pub fn agora() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn ha(horas: i64) -> String {
    (chrono::Local::now() - chrono::Duration::hours(horas)).format("%Y-%m-%dT%H:%M:%S").to_string()
}
