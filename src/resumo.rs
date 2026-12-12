//! Resumo diário em Markdown (resumos/AAAA-MM-DD.md).

use std::collections::HashMap;

use anyhow::Result;
use serde_json::Value;

use crate::config::{self, Config, Modo};
use crate::triagem::{ACOES, log};
use crate::{banco, ia};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn quem(r: &Value) -> String {
    let n = s(r, "nome");
    if n.is_empty() { s(r, "remetente") } else { n }
}

pub fn resumo(horas: i64, modelo: Option<&str>) -> Result<String> {
    let c = Config::carregar()?;
    let con = banco::abrir()?;
    let rows = banco::linhas(&con, "SELECT * FROM emails WHERE processado_em>=? ORDER BY data DESC", [config::ha(horas)])?;
    let hoje = chrono::Local::now().format("%Y-%m-%d").to_string();
    let simulado = c.modo != Modo::Executar;

    let linha = |r: &Value| format!("- `#{}` **{}**: {}", r["id"], quem(r), s(r, "resumo"));
    let pede = |r: &Value| r["precisa_acao"].as_i64().unwrap_or(0) != 0;
    let importantes: Vec<&Value> = rows.iter().filter(|r| r["acao"] == "manter").collect();

    let mut destaques = String::new();
    if !importantes.is_empty() {
        let lista: Vec<String> = importantes
            .iter()
            .take(60)
            .map(|r| format!("- [{}] {}: {} — {}", s(r, "categoria"), quem(r), s(r, "assunto"), s(r, "resumo")))
            .collect();
        let idioma = c.idioma();
        destaques = match ia::chat(
            modelo.unwrap_or(&c.modelo_resumo),
            &[
                ia::sistema(format!(
                    "Você escreve o resumo diário de email de {}, em {idioma}, direto e curto, \
                     em texto corrido (sem negrito nem títulos). Só use o que está na lista. \
                     Não exagere nem interprete: 'novo acesso' não é 'acesso não autorizado'. \
                     Emails parecidos viram uma frase só. Não comente sobre o próprio resumo. \
                     Escreva sempre em {idioma}, mesmo quando os emails estão em outro idioma.",
                    c.nome_curto()
                )),
                // repetir o idioma no fim: modelo pequeno tende a seguir o idioma da lista
                ia::usuario(format!(
                    "Em no máximo 4 frases, diga o que importa hoje nestes emails \
                     (o que pede ação primeiro, depois o resto):\n{}\n\nResponda em {idioma}.",
                    lista.join("\n")
                )),
            ],
            None,
            0.2,
        ) {
            Ok(t) => t.trim().to_string(),
            Err(e) => format!("(não consegui gerar o texto: {e})"),
        };
    }

    let mut md = vec![
        format!("# Resumo de email — {hoje}"),
        String::new(),
        format!(
            "Últimas {horas} h: {} emails triados.{}",
            rows.len(),
            if simulado { " **Modo simulação: nada foi alterado no Gmail.**" } else { "" }
        ),
        String::new(),
    ];
    if !destaques.is_empty() {
        md.extend(["## O que importa".into(), String::new(), destaques, String::new()]);
    }
    let acao: Vec<&&Value> = importantes.iter().filter(|r| pede(r)).collect();
    if !acao.is_empty() {
        md.extend(["## Pedem ação sua".into(), String::new()]);
        md.extend(acao.iter().map(|r| linha(r)));
        md.push(String::new());
    }
    let resto: Vec<&&Value> = importantes.iter().filter(|r| !pede(r)).collect();
    if !resto.is_empty() {
        md.extend(["## Na caixa de entrada".into(), String::new()]);
        md.extend(resto.iter().map(|r| linha(r)));
        md.push(String::new());
    }
    for (a, titulo) in [("arquivar", "Arquivados"), ("lixeira", "Para a lixeira")] {
        let grupo: Vec<&Value> = rows.iter().filter(|r| r["acao"] == a).collect();
        if grupo.is_empty() {
            continue;
        }
        let mut cont: HashMap<String, usize> = HashMap::new();
        for r in &grupo {
            *cont.entry(s(r, "categoria")).or_default() += 1;
        }
        let mut cont: Vec<_> = cont.into_iter().collect();
        cont.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
        md.extend([
            format!("## {titulo} ({})", grupo.len()),
            String::new(),
            cont.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", "),
            String::new(),
        ]);
        md.extend(grupo.iter().map(|r| {
            format!("- `#{}` {}: {}", r["id"], s(r, "remetente"), s(r, "assunto").chars().take(70).collect::<String>())
        }));
        md.push(String::new());
    }
    md.extend(["---".into(), format!("Corrigir algo: `selo corrigir ID {} [Categoria]`", ACOES.join("|"))]);
    let texto = md.join("\n") + "\n";

    let dir = config::dir_resumos();
    std::fs::create_dir_all(&dir)?;
    let destino = dir.join(format!("{hoje}.md"));
    std::fs::write(&destino, &texto)?;
    log(format!("Resumo salvo em {}", destino.display()));
    Ok(texto)
}

/// O resumo mais recente: (nome do arquivo, texto).
pub fn ultimo() -> Result<Option<(String, String)>> {
    let dir = config::dir_resumos();
    if !dir.exists() {
        return Ok(None);
    }
    let mut arqs: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    arqs.sort();
    match arqs.pop() {
        Some(p) => Ok(Some((
            p.file_name().unwrap().to_string_lossy().into_owned(),
            std::fs::read_to_string(&p)?,
        ))),
        None => Ok(None),
    }
}
