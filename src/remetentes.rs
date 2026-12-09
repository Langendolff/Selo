//! Diagnóstico só leitura: agrupa os emails de uma pasta por remetente.
//! Não apaga, não move e não marca nada como lido.

use std::collections::HashMap;

use anyhow::Result;
use serde::Serialize;

use crate::{config, mime};

#[derive(Default, Serialize)]
struct Remetente {
    nome: String,
    qtd: usize,
    unsub: String,
    one_click: bool,
    ultimo: String,
}

pub fn diagnostico(pasta: &str) -> Result<()> {
    let mut imap = config::conectar()?;
    imap.abrir(pasta, true)?;
    let uids = imap.buscar("ALL")?;
    eprintln!("{} emails em {pasta}. Lendo cabeçalhos...", uids.len());
    let mut rem: HashMap<String, Remetente> = HashMap::new();
    for (i, lote) in uids.chunks(500).enumerate() {
        let itens = imap.fetch(lote, "(UID BODY.PEEK[HEADER.FIELDS (FROM DATE LIST-UNSUBSCRIBE LIST-UNSUBSCRIBE-POST)])")?;
        for it in itens {
            let Some(m) = mime::ler(it.corpo()) else { continue };
            let c = mime::cabecalho(&m);
            let addr = if c.de.is_empty() { "(desconhecido)".to_string() } else { c.de };
            let r = rem.entry(addr).or_default();
            r.qtd += 1;
            if r.nome.is_empty() {
                r.nome = c.de_nome;
            }
            if let Some(u) = m.header_raw("List-Unsubscribe") {
                r.unsub = u.split_whitespace().collect::<Vec<_>>().join(" ");
                r.one_click = m.header_raw("List-Unsubscribe-Post").is_some();
            }
            let d: String = c.data.chars().take(10).collect();
            if d > r.ultimo {
                r.ultimo = d;
            }
        }
        eprintln!("  {}/{}", ((i + 1) * 500).min(uids.len()), uids.len());
    }
    imap.sair();

    let mut ranking: Vec<_> = rem.into_iter().collect();
    ranking.sort_by(|a, b| b.1.qtd.cmp(&a.1.qtd).then(a.0.cmp(&b.0)));
    let saida = config::dir_dados().join("remetentes.json");
    std::fs::create_dir_all(config::dir_dados())?;
    let mapa: serde_json::Map<String, serde_json::Value> =
        ranking.iter().map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap())).collect();
    std::fs::write(&saida, serde_json::to_string_pretty(&mapa)?)?;

    let com_unsub: usize = ranking.iter().filter(|(_, v)| !v.unsub.is_empty()).map(|(_, v)| v.qtd).sum();
    println!("\nTotal: {} emails, {} remetentes.", uids.len(), ranking.len());
    println!("{com_unsub} emails vêm de listas com opção de descadastro.\n");
    println!("{:>5}  {:10}  UNSUB  REMETENTE", "QTD", "ÚLTIMO");
    for (addr, v) in ranking.iter().take(50) {
        let flag = if v.unsub.is_empty() { "-" } else { "sim" };
        println!("{:>5}  {:10}  {flag:5}  {} <{addr}>", v.qtd, v.ultimo, v.nome.chars().take(30).collect::<String>());
    }
    println!("\nResultado completo salvo em {}", saida.display());
    Ok(())
}
