//! Aprendizado: lê no Gmail o que você mudou nos emails triados e transforma em
//! correção e regra.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

use crate::config::{self, Config};
use crate::triagem::{categorias, log, rotulo};
use crate::banco;

struct Linha {
    gmid: String,
    remetente: String,
    assunto: String,
    acao: String,
    categoria: String,
}

pub fn aprender() -> Result<()> {
    let _ = Config::carregar()?;
    let con = banco::abrir()?;
    let mut st = con.prepare(
        "SELECT gmid, remetente, assunto, acao, categoria FROM emails WHERE aplicado=1 AND processado_em>=?",
    )?;
    let linhas: Vec<Linha> = st
        .query_map([config::ha(24 * 30)], |r| {
            Ok(Linha { gmid: r.get(0)?, remetente: r.get(1)?, assunto: r.get(2)?, acao: r.get(3)?, categoria: r.get(4)? })
        })?
        .collect::<Result<_, _>>()?;
    drop(st);

    if !linhas.is_empty() {
        let mut imap = config::conectar()?;
        let allmail = imap.pasta_especial("\\All")?;
        // rótulos de cada email em "Todos os e-mails"; quem não está lá foi para a lixeira
        imap.abrir(&allmail, true)?;
        let mut estado: HashMap<&str, Vec<String>> = HashMap::new();
        for l in &linhas {
            if let Some(&u) = imap.buscar_msgid(&l.gmid)?.first()
                && let Some(it) = imap.fetch(&[u], "(UID X-GM-LABELS)")?.into_iter().next()
            {
                estado.insert(&l.gmid, it.lista("X-GM-LABELS"));
            }
        }
        imap.sair();

        // marcador do Gmail -> categoria já gerida pelo Selo
        let cats: HashMap<String, String> = categorias()?.into_iter().map(|c| (rotulo(&c), c)).collect();
        let mut novos = 0;
        for l in &linhas {
            let (mut acao_real, mut cat_real) = (l.acao.clone(), l.categoria.clone());
            match estado.get(l.gmid.as_str()) {
                None => acao_real = "lixeira".into(), // lixeira ou apagado
                Some(rotulos) => {
                    let na_inbox = rotulos.iter().any(|r| r == "\\Inbox");
                    if l.acao == "lixeira" {
                        acao_real = if na_inbox { "manter" } else { "arquivar" }.into();
                    } else if l.acao == "arquivar" && na_inbox {
                        acao_real = "manter".into();
                    }
                    // marcador de categoria diferente do que a IA deu = você mudou a categoria,
                    // tenha tirado o antigo ("mover para") ou só acrescentado o novo
                    let outra = rotulos
                        .iter()
                        .filter_map(|r| cats.get(r))
                        .find(|c| **c != l.categoria);
                    if let Some(c) = outra {
                        cat_real = c.to_string();
                    }
                }
            }
            if (acao_real.as_str(), cat_real.as_str()) != (l.acao.as_str(), l.categoria.as_str()) {
                con.execute(
                    "INSERT OR REPLACE INTO feedback VALUES (?,?,?,?,?,?,?,?)",
                    params![l.gmid, l.remetente, l.assunto, l.acao, acao_real, l.categoria, cat_real, config::agora()],
                )?;
                novos += 1;
            }
        }
        log(format!("Aprendizado: {} emails conferidos, {novos} correções suas registradas", linhas.len()));
    }
    recalcular_regras(&con)
}
/// Marcadores que os filtros da versão em Python criavam fora do IA/.
const ANTIGOS: &[&str] = &[
    "Compras", "Finanças", "Redes sociais", "Jogos", "Streaming", "Dev e nuvem", "IA",
    "Apps e ferramentas", "Trabalho e estudo", "Serviços",
];

/// Lista os marcadores do Gmail. Com `limpar`, apaga os antigos da versão em Python.
pub fn marcadores(limpar: bool) -> Result<()> {
    let mut imap = config::conectar()?;
    let pastas = imap.listar_pastas()?;
    let r = (|| -> Result<()> {
        for p in &pastas {
            let nome = crate::imap::de_utf7(&p.nome);
            if p.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Noselect")) || nome.starts_with("[Gmail]") {
                continue;
            }
            let antigo = ANTIGOS.contains(&nome.as_str());
            if limpar && antigo && nome == "IA" {
                // "IA" é também o pai dos IA/…: apagar poderia levar os filhos junto,
                // então só tiro o marcador dos emails que o têm
                imap.abrir(&p.nome, false)?;
                let uids = imap.buscar("ALL")?;
                for lote in uids.chunks(500) {
                    imap.store(lote, "-X-GM-LABELS", "(\"IA\")")?;
                }
                println!("limpo    IA (marcador tirado de {} emails; os IA/… ficam)", uids.len());
            } else if limpar && antigo {
                let ok = imap.comando(&format!("DELETE {}", crate::imap::q(&p.nome)))?.ok;
                println!("{} {nome}", if ok { "apagado " } else { "FALHOU  " });
            } else {
                println!("{} {nome}", if antigo { "antigo  " } else { "        " });
            }
        }
        Ok(())
    })();
    imap.sair();
    r
}

/// Migra marcadores IA/Antiga para marcadores diretos, sem apagar emails.
/// Só remove um rótulo antigo depois de copiar seu conjunto aos novos rótulos.
pub fn migrar_ia() -> Result<()> {
    let con = banco::abrir()?;
    let mut imap = config::conectar()?;
    let resultado = (|| -> Result<()> {
        let pastas = imap.listar_pastas()?;
        let mut migrados = 0usize;
        for p in pastas.iter().filter(|p| crate::imap::de_utf7(&p.nome).starts_with("IA/")) {
            let nome = crate::imap::de_utf7(&p.nome);
            let antigo = nome.trim_start_matches("IA/");
            let destino = if antigo == "IA" { "Inteligência artificial" } else { antigo };
            let cat = match crate::triagem::criar_categoria(&con, destino, "Migrada de um marcador IA/ antigo", false)? {
                Some(c) => c,
                None => { log(format!("marcador não migrado (nome inválido): {nome}")); continue; }
            };
            imap.abrir(&p.nome, false)?;
            let uids = imap.buscar("ALL")?;
            imap.criar(&cat)?;
            for lote in uids.chunks(200) {
                if !imap.store(lote, "+X-GM-LABELS", &crate::imap::rotulo_q(&cat))? {
                    anyhow::bail!("não consegui copiar o marcador {nome}");
                }
                if !imap.store(lote, "-X-GM-LABELS", &crate::imap::rotulo_q(&nome))? {
                    anyhow::bail!("não consegui retirar o marcador antigo {nome}");
                }
            }
            let apagou = imap.comando(&format!("DELETE {}", crate::imap::q(&p.nome)))?.ok;
            if !apagou { anyhow::bail!("os emails foram preservados, mas não consegui excluir o marcador {nome}"); }
            migrados += uids.len();
        }
        // O marcador pai IA também é removido, depois de migrar seus emails para a categoria renomeada.
        if let Some(p) = pastas.iter().find(|p| crate::imap::de_utf7(&p.nome) == "IA") {
            if !p.flags.iter().any(|f| f == "\\Noselect") {
                imap.abrir(&p.nome, false)?;
                let uids = imap.buscar("ALL")?;
                imap.criar("Inteligência artificial")?;
                for lote in uids.chunks(200) {
                    if !imap.store(lote, "+X-GM-LABELS", &crate::imap::rotulo_q("Inteligência artificial"))?
                        || !imap.store(lote, "-X-GM-LABELS", &crate::imap::rotulo_q("IA"))? {
                        anyhow::bail!("não consegui migrar emails do marcador IA");
                    }
                }
                migrados += uids.len();
            }
            if !imap.comando(&format!("DELETE {}", crate::imap::q(&p.nome)))?.ok {
                anyhow::bail!("emails preservados, mas o marcador pai IA não pôde ser removido");
            }
        }
        log(format!("Migração concluída: {migrados} email(s) receberam marcadores diretos; marcador IA removido."));
        Ok(())
    })();
    imap.sair();
    resultado
}

/// Correção sua vira regra; regra manual só cede a uma correção posterior.
/// Não há mais regra automática (três decisões iguais viravam regra e passavam
/// por cima da IA); as que sobraram de antes são apagadas aqui.
pub fn recalcular_regras(con: &Connection) -> Result<()> {
    let agora = config::agora();
    con.execute("DELETE FROM regras WHERE origem='auto'", [])?;
    let fb = banco::linhas(con, "SELECT remetente, acao_real, cat_real, em FROM feedback ORDER BY em, rowid", [])?;
    for f in &fb {
        let rem = f["remetente"].as_str().unwrap_or("");
        let anterior: Option<(String, String)> = con
            .query_row("SELECT origem, em FROM regras WHERE alvo=?", [rem], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if anterior.as_ref().is_some_and(|(origem, em)| origem == "manual" && em.as_str() > f["em"].as_str().unwrap_or("")) {
            continue; // a regra manual só cede a uma correção mais recente
        }
        con.execute(
            "INSERT OR REPLACE INTO regras VALUES (?,?,?,?,?,?)",
            params![rem, f["acao_real"].as_str(), f["cat_real"].as_str(), "correcao", 1, agora],
        )?;
    }
    Ok(())
}
