//! Conversa com o modelo local no Ollama.

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};

pub struct Msg<'a>(pub &'a str, pub String);

pub fn sistema(t: impl Into<String>) -> Msg<'static> {
    Msg("system", t.into())
}
pub fn usuario(t: impl Into<String>) -> Msg<'static> {
    Msg("user", t.into())
}

/// Manda as mensagens e devolve o texto da resposta. Com `schema`, o Ollama
/// força a saída a ser um JSON naquele formato.
pub fn chat(modelo: &str, mensagens: &[Msg], schema: Option<&Value>, temp: f64) -> Result<String> {
    match chat_uma_vez(modelo, mensagens, schema, temp) {
        // o Ollama caiu (o kernel mata ele quando falta RAM) e o systemd o reinicia:
        // espera voltar e tenta mais uma vez, em vez de perder o email
        Err(e) if e.chain().any(|c| c.downcast_ref::<ureq::Error>().is_some_and(|u| matches!(u, ureq::Error::Transport(_)))) => {
            crate::triagem::log(format!("  Ollama não respondeu ({e:#}); esperando ele voltar…"));
            if esperar_ollama(Duration::from_secs(180)) {
                chat_uma_vez(modelo, mensagens, schema, temp)
            } else {
                Err(e)
            }
        }
        r => r,
    }
}

/// Espera o Ollama responder de novo, até `max`. Devolve se voltou.
fn esperar_ollama(max: Duration) -> bool {
    let Ok(cfg) = crate::config::Config::carregar() else { return false };
    let url = format!("{}/api/tags", cfg.ollama.trim_end_matches('/'));
    let inicio = std::time::Instant::now();
    while inicio.elapsed() < max {
        std::thread::sleep(Duration::from_secs(5));
        if ureq::get(&url).timeout(Duration::from_secs(3)).call().is_ok() {
            return true;
        }
    }
    false
}

fn chat_uma_vez(modelo: &str, mensagens: &[Msg], schema: Option<&Value>, temp: f64) -> Result<String> {
    let cfg = crate::config::Config::carregar()?;
    let msgs: Vec<Value> = mensagens.iter().map(|m| json!({"role": m.0, "content": m.1})).collect();
    let mut corpo = json!({
        "model": modelo, "messages": msgs, "stream": false, "think": false,
        "keep_alive": "10m", "options": {"temperature": temp, "num_ctx": 8192}
    });
    if let Some(s) = schema {
        corpo["format"] = s.clone();
    }
    let r: Value = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(600))
        .build()
        .post(&format!("{}/api/chat", cfg.ollama.trim_end_matches('/')))
        .send_json(corpo)
        .context("falando com o Ollama")?
        .into_json()?;
    r["message"]["content"]
        .as_str()
        .map(sem_raciocinio)
        .context("resposta do Ollama sem texto")
}

/// Modelos que pensam mesmo com `think: false` mandam o raciocínio antes de `</think>`:
/// fica só o que vem depois.
fn sem_raciocinio(t: &str) -> String {
    match t.rfind("</think>") {
        Some(i) => t[i + "</think>".len()..].trim().to_string(),
        None => t.to_string(),
    }
}

#[cfg(test)]
mod testes {
    #[test]
    fn tira_o_raciocinio() {
        assert_eq!(super::sem_raciocinio("Okay, let me think...\n</think>\n\nOi, como vai?"), "Oi, como vai?");
        assert_eq!(super::sem_raciocinio("{\"r\": \"Oi\"}"), "{\"r\": \"Oi\"}");
    }
}
