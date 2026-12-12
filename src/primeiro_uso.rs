//! Primeiro uso: conta do Gmail, nome, perfil e se o Ollama tem o modelo.
//! Serve ao `selo configurar` (terminal) e à tela de boas-vindas do app.

use std::io::{BufRead, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::config::{self, Config};

/// O que falta para o Selo funcionar, para o app mostrar.
pub fn estado() -> Value {
    let c = Config::carregar().unwrap_or_default();
    let (ollama, modelos) = modelos_instalados(&c);
    let modelo_ok = modelos.iter().any(|m| mesmo_modelo(m, &c.modelo_triagem));
    json!({
        "credenciais": config::tem_credenciais(),
        "email": config::credenciais().map(|(u, _)| u).unwrap_or_default(),
        "nome": c.nome_remetente,
        "perfil": c.perfil,
        "idioma": c.idioma(),
        "idiomas": config::IDIOMAS.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
        "modelo": c.modelo_triagem,
        "ollama": ollama,
        "modelo_ok": modelo_ok,
    })
}

/// "qwen3:4b" e "qwen3:4b-q4_K_M" contam como o mesmo; sem tag vale "latest".
fn mesmo_modelo(instalado: &str, pedido: &str) -> bool {
    let com_tag = |s: &str| if s.contains(':') { s.to_string() } else { format!("{s}:latest") };
    let (i, p) = (com_tag(instalado), com_tag(pedido));
    i == p || i.starts_with(&format!("{p}-"))
}

/// Se o Ollama respondeu e os modelos que ele tem.
fn modelos_instalados(c: &Config) -> (bool, Vec<String>) {
    let url = format!("{}/api/tags", c.ollama.trim_end_matches('/'));
    let Ok(r) = ureq::get(&url).timeout(Duration::from_secs(3)).call() else { return (false, vec![]) };
    let v: Value = r.into_json().unwrap_or_default();
    let nomes = v["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(String::from)).collect();
    (true, nomes)
}

/// Testa o login no Gmail e, se entrar, grava credenciais, nome, perfil e idioma da IA
/// (vazio fica o do sistema).
pub fn salvar(email: &str, senha: &str, nome: &str, perfil: &str, idioma: &str) -> Result<()> {
    let (email, senha) = (email.trim(), senha.trim().replace(' ', ""));
    if !email.contains('@') {
        bail!("email inválido");
    }
    if senha.len() != 16 {
        bail!("a senha de app do Google tem 16 letras (sem contar espaços); a senha normal da conta não funciona");
    }
    crate::imap::Imap::conectar(email, &senha)
        .context("o Gmail não aceitou: confira o email e a senha de app, e se o IMAP está ligado")?;
    config::salvar_credenciais(email, &senha)?;
    let mut c = Config::carregar().unwrap_or_default();
    c.nome_remetente = nome.trim().to_string();
    c.perfil = perfil.trim().to_string();
    // grava o idioma por extenso, para não mudar sozinho se o LANG do sistema mudar
    c.idioma = if idioma.trim().is_empty() { c.idioma() } else { idioma.trim().to_string() };
    c.salvar()
}

/// `selo configurar`: pergunta no terminal.
pub fn interativo() -> Result<()> {
    let c = Config::carregar().unwrap_or_default();
    println!("Configurar o Selo\n");
    println!("O Selo entra no Gmail com uma senha de app, não com a sua senha normal.");
    println!("Crie uma em https://myaccount.google.com/apppasswords (precisa da verificação em duas etapas ligada).\n");
    let email = perguntar("Email do Gmail", &config::credenciais().map(|(u, _)| u).unwrap_or_default())?;
    let senha = perguntar_escondido("Senha de app (16 letras)")?;
    let nome = perguntar("Seu nome (vai no remetente dos emails)", &c.nome_remetente)?;
    println!("\nUma ou duas frases sobre você ajudam a IA a separar melhor.");
    println!("Ex.: \"Sou professora de química numa escola estadual e faço mestrado na UFRGS.\"");
    let perfil = perguntar("Sobre você (opcional)", &c.perfil)?;
    let nomes: Vec<&str> = config::IDIOMAS.iter().map(|(_, n)| *n).collect();
    println!("\nIdioma em que a IA escreve resumos e explicações ({}).", nomes.join(", "));
    let idioma = perguntar("Idioma da IA", &c.idioma())?;
    print!("\nTestando o login no Gmail… ");
    std::io::stdout().flush()?;
    salvar(&email, &senha, &nome, &perfil, &idioma)?;
    println!("entrou.");
    let e = estado();
    if e["ollama"] != true {
        println!("\nAviso: o Ollama não respondeu em {}. Instale em https://ollama.com e deixe ele rodando.", c.ollama);
    } else if e["modelo_ok"] != true {
        println!("\nFalta baixar o modelo: ollama pull {}", c.modelo_triagem);
    }
    println!("\nPronto. Abra com `selo app` (janela) ou `selo painel` (navegador).");
    println!("O Selo começa em modo simulação: mostra o que faria sem mexer no Gmail.");
    Ok(())
}

fn perguntar(rotulo: &str, padrao: &str) -> Result<String> {
    if padrao.is_empty() { print!("{rotulo}: ") } else { print!("{rotulo} [{padrao}]: ") }
    std::io::stdout().flush()?;
    let mut l = String::new();
    std::io::stdin().lock().read_line(&mut l)?;
    let l = l.trim();
    Ok(if l.is_empty() { padrao.to_string() } else { l.to_string() })
}

/// Lê sem mostrar o que se digita (stty no Unix; fora dele, mostra).
fn perguntar_escondido(rotulo: &str) -> Result<String> {
    print!("{rotulo}: ");
    std::io::stdout().flush()?;
    let stty = |arg: &str| std::process::Command::new("stty").arg(arg).stdin(std::process::Stdio::inherit()).status();
    let escondeu = stty("-echo").is_ok_and(|s| s.success());
    let mut l = String::new();
    let r = std::io::stdin().lock().read_line(&mut l);
    if escondeu {
        let _ = stty("echo");
        println!();
    }
    r?;
    Ok(l.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_de_modelo() {
        assert!(mesmo_modelo("qwen3:4b", "qwen3:4b"));
        assert!(mesmo_modelo("qwen3:4b-q4_K_M", "qwen3:4b"));
        assert!(mesmo_modelo("llama3:latest", "llama3"));
        assert!(!mesmo_modelo("qwen3:8b", "qwen3:4b"));
        assert!(!mesmo_modelo("qwen3:14b", "qwen3:1"));
    }
}
