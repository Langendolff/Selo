//! Move códigos de uso único à lixeira quando a validade relativa escrita no email vence.

use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use regex::Regex;

use crate::config::{self, Config, Modo};
use crate::triagem::log;
use crate::mime;

static RE_CODIGO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:verification|authentication|activation|login|sign[- ]?in|one[- ]time|security).{0,45}(?:code|passcode|password|otp|c[oó]digo)|(?:code|c[oó]digo).{0,45}(?:expires?|expir\w*|verific|login|ativa|acesso)|\botp\b")
        .unwrap()
});
static RE_VALIDADE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:expira\w*|vence\w*|expires?\w*|v[aá]lid[oa]s?|valid(?:ity)?(?:\s+for)?)\s+(?:(?:em|in|after|for|por)\s+)?(\d{1,4})\s*(minutos?|minutes?|mins?|horas?|hours?|h|dias?|days?)")
        .unwrap()
});

fn expiracao(data: &str, texto: &str) -> Option<i64> {
    let mut captura = None;
    for codigo in RE_CODIGO.find_iter(texto) {
        let inicio = texto[..codigo.start()].char_indices().rev().nth(119).map(|(i, _)| i).unwrap_or(0);
        let resto = &texto[codigo.end()..];
        let fim = resto.char_indices().nth(220).map(|(i, _)| codigo.end() + i).unwrap_or(texto.len());
        let trecho = &texto[inicio..fim];
        if let Some(c) = RE_VALIDADE.captures(trecho) { captura = Some(c); break; }
    }
    let c = captura?;
    let n = c.get(1)?.as_str().parse::<i64>().ok()?;
    let unidade = c.get(2)?.as_str().to_lowercase();
    let segundos = if unidade.starts_with("min") { n.checked_mul(60)? }
        else if unidade == "h" || unidade.starts_with("hora") || unidade.starts_with("hour") { n.checked_mul(3600)? }
        else { n.checked_mul(86400)? };
    DateTime::parse_from_rfc3339(data).ok()?.checked_add_signed(Duration::seconds(segundos)).map(|d| d.timestamp())
}

/// Examina códigos com prazo relativo explícito; sem texto de validade confiável, mantém.
pub fn limpar(simular: bool) -> Result<()> {
    let c = Config::carregar()?;
    let executar = c.modo == Modo::Executar && !simular;
    let mut imap = config::conectar()?;
    let r = (|| -> Result<()> {
        let todos = imap.pasta_especial("\\All")?;
        let lixeira = imap.pasta_especial("\\Trash")?;
        imap.abrir(&todos, !executar)?;
        let busca = "newer_than:90d {code verification login otp passcode password código verificação acesso ativação senha}";
        let uids = imap.buscar_gmail(busca)?;
        let agora = Utc::now().timestamp();
        let mut vencidos = Vec::new();
        for lote in uids.chunks(50) {
            for it in imap.fetch(lote, "(UID FLAGS X-GM-LABELS BODY.PEEK[])")? {
                if it.lista("FLAGS").iter().any(|f| f == "\\Flagged")
                    || it.lista("X-GM-LABELS").iter().any(|f| f == "\\Trash") { continue; }
                let Some(m) = mime::ler(it.corpo()) else { continue };
                let c = mime::cabecalho(&m);
                let texto = format!("{}\n{}", c.assunto, mime::texto_completo(&m, 12000).0);
                if expiracao(&c.data, &texto).is_some_and(|fim| fim < agora) { vencidos.push(it.uid()); }
            }
        }
        log(format!("Códigos temporários: {} vencido(s) elegível(is) (modo {})", vencidos.len(), if executar { "executar" } else { "simulação" }));
        if executar {
            for lote in vencidos.chunks(100) {
                if !imap.mover(lote, &lixeira)? { anyhow::bail!("o Gmail recusou mover códigos vencidos à lixeira"); }
            }
        } else if !vencidos.is_empty() {
            log("(simulação: nenhum email foi movido)");
        }
        Ok(())
    })();
    imap.sair();
    r
}
