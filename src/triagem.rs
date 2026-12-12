//! Triagem: classifica os emails novos da INBOX com regras + IA e aplica no Gmail.
//!
//! Ações: manter (fica na INBOX), arquivar (sai da INBOX, fica rotulado),
//! lixeira (vai para a Lixeira, recuperável por 30 dias). Nada é apagado de vez.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{self, Config, Modo};
use crate::imap::{Imap, rotulo_q};
use crate::{banco, ia, mime};

pub const DESCRICAO_OUTROS: &str = "o que não encaixa em nenhuma outra categoria";

/// As categorias de fábrica das versões até a 0.2. Instalação nova não ganha mais estas
/// (as categorias nascem do seu correio); bancos antigos seguem recebendo as descrições.
pub const CATEGORIAS: &[(&str, &str)] = &[
    ("Pessoal", "pessoas escrevendo diretamente para você (amigos, família, contatos)"),
    ("Trabalho e estudos", "trabalho, escola ou faculdade: colegas, chefia, professores, disciplinas, eventos, editais"),
    ("Projetos", "seus projetos pessoais: repositórios, issues, PRs, usuários dos seus apps"),
    ("Dev e nuvem", "serviços de desenvolvimento e nuvem (GitHub, hospedagem, Oracle Cloud, Vercel, APIs, Google Play Console) e avisos das contas deles"),
    ("Finanças", "bancos, cartões, faturas, pagamentos, Pix, comprovantes, impostos, alertas de acesso/segurança de banco"),
    ("Finanças/Faturas", "faturas de cartões, bancos e serviços financeiros"),
    ("Compras", "pedidos, rastreio, entregas, recibos e mensagens comuns de lojas"),
    ("Compras/Notas fiscais", "somente emails com evidência fiscal explícita: NF-e, nota fiscal, DANFE, chave de acesso, documento fiscal ou XML"),
    ("Serviços", "operadora, apps de transporte e comida, assinaturas, contas de casa"),
    ("Vagas", "alertas de emprego e recrutamento (Glassdoor, Indeed, LinkedIn Vagas, Gupy)"),
    ("Redes sociais", "notificações e digests de LinkedIn, Instagram, X, Reddit, Quora etc."),
    ("Promoções", "propaganda, newsletters de marketing, ofertas, cupons"),
    ("Jogos", "lojas e plataformas de jogos (Steam, Epic, GOG, EA, Ubisoft), mods, contas de jogo"),
    ("Streaming", "música e vídeo (Spotify, YouTube, Netflix, Prime Video etc.)"),
    ("Inteligência artificial", "serviços de inteligência artificial (Anthropic/Claude, OpenAI/ChatGPT, Manus, DeepL, ElevenLabs)"),
    ("Apps e ferramentas", "contas de apps e programas do dia a dia (conta Google, Microsoft, Proton, Firefox, VPN, Zotero, Waze, apps de saúde e agenda), incluindo códigos de login e alertas de segurança dessas contas"),
    ("Cursos", "cursos online, plataformas de ensino, idiomas, certificados (Coursera, Alura, Udemy)"),
    ("Outros", DESCRICAO_OUTROS),
];

pub const ACOES: &[&str] = &["manter", "arquivar", "lixeira"];

/// Quantas categorias a IA pode criar sozinha, para não virar uma por email.
const MAX_CRIADAS_PELA_IA: i64 = 15;

/// Categorias (nome, descrição): as de fábrica e as criadas, "Outros" por último.
pub fn lista_categorias(con: &Connection) -> Result<Vec<(String, String)>> {
    let mut st = con.prepare("SELECT nome, COALESCE(descricao,'') FROM categorias ORDER BY nome='Outros', em, nome")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn categorias() -> Result<Vec<String>> {
    Ok(lista_categorias(&banco::abrir()?)?.into_iter().map(|c| c.0).collect())
}

/// Para comparar nomes: minúsculo, sem acento, sem espaço extra.
pub(crate) fn chave(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cria (ou acha, se já existe com outra grafia) uma categoria. Uma barra separa pai e filha.
/// `pela_ia` respeita o limite de categorias novas; você cria quantas quiser.
pub fn criar_categoria(con: &Connection, nome: &str, descricao: &str, pela_ia: bool) -> Result<Option<String>> {
    criar_categoria_com(con, nome, descricao, if pela_ia { "ia" } else { "voce" })
}

/// Como `criar_categoria`, com a origem explícita: "ia" (criada no meio da triagem, conta no
/// limite), "voce", ou "descoberta" (a leva inicial que a IA propõe numa instalação nova).
pub fn criar_categoria_com(con: &Connection, nome: &str, descricao: &str, origem: &str) -> Result<Option<String>> {
    let pela_ia = origem == "ia";
    let partes: Vec<String> = nome.split('/').map(|p| p.trim().split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    if !(1..=2).contains(&partes.len())
        || partes.iter().any(|p| p.chars().count() < 3 || p.chars().count() > 30 || p.chars().any(|c| "\\\"'<>[]{}".contains(c)) || chave(p) == "nova")
    {
        return Ok(None);
    }
    let partes: Vec<String> = partes.into_iter().map(|p| {
        let mut cs = p.chars();
        cs.next().map(|c| c.to_uppercase().chain(cs).collect()).unwrap_or_default()
    }).collect();
    if partes.len() == 2 && !lista_categorias(con)?.iter().any(|(n, _)| chave(n) == chave(&partes[0])) {
        return Ok(None);
    }
    let limpo = partes.join("/");
    if let Some((existente, _)) = lista_categorias(con)?.into_iter().find(|(n, _)| chave(n) == chave(&limpo)) {
        return Ok(Some(existente));
    }
    if pela_ia && banco::contar(con, "SELECT COUNT(*) FROM categorias WHERE origem='ia'") >= MAX_CRIADAS_PELA_IA {
        return Ok(None);
    }
    con.execute(
        "INSERT INTO categorias VALUES (?,?,?,?)",
        params![limpo, descricao.trim(), origem, config::agora()],
    )?;
    Ok(Some(limpo))
}

pub fn rotulo(cat: &str) -> String {
    cat.to_string()
}

pub fn log(s: impl AsRef<str>) {
    eprintln!("{}", s.as_ref());
}

/// Erro de uso (entrada inválida): o painel responde 400 em vez de 500.
#[derive(Debug)]
pub struct ErroUso(pub String);
impl std::fmt::Display for ErroUso {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ErroUso {}

pub fn validar(acao: &str, cat: Option<&str>) -> Result<()> {
    let cats = categorias()?;
    if !ACOES.contains(&acao) || cat.is_some_and(|c| !cats.iter().any(|x| x == c)) {
        return Err(ErroUso(format!(
            "ação deve ser {}; categoria deve ser uma de: {} (crie outra com `selo categoria`)",
            ACOES.join("|"),
            cats.join(", ")
        ))
        .into());
    }
    Ok(())
}

// ---------- emails da INBOX ----------

pub struct Email {
    pub uid: u32,
    pub gmid: String,
    pub remetente: String,
    pub nome: String,
    pub dominio: String,
    pub assunto: String,
    pub data: String,
    pub unsub: bool,
    pub texto: String,
    /// Evidência no próprio email; domínio e regras do remetente não bastam para NF-e.
    pub documento_fiscal: bool,
    /// Categoria que já foi aplicada no Gmail numa triagem anterior que falhou.
    pub cat_anterior: Option<String>,
    /// Ação efetiva anterior, preservada ao reclassificar por categoria.
    pub acao_anterior: Option<String>,
    pub precisa_acao_anterior: Option<bool>,
}

/// Motivo gravado quando o modelo não respondeu. Esses emails voltam para a fila.
const FALHOU: &str = "modelo falhou";

/// Falhas seguidas do modelo que param a triagem (o Ollama caiu, não adianta seguir).
const FALHAS_SEGUIDAS: usize = 3;

static RE_EVIDENCIA_FISCAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(nota\s+fiscal|nf[\s-]?e\b|danfe\b|chave\s+de\s+acesso|documento\s+fiscal|comprovante\s+fiscal)").unwrap()
});

fn evidencia_fiscal(assunto: &str, texto: &str, anexos: &[mime::Anexo]) -> bool {
    RE_EVIDENCIA_FISCAL.is_match(assunto)
        || RE_EVIDENCIA_FISCAL.is_match(texto)
        || anexos.iter().any(|a| {
            let nome = a.nome.to_lowercase();
            RE_EVIDENCIA_FISCAL.is_match(&nome) || nome.ends_with(".xml")
        })
}

#[derive(Debug, Clone, Deserialize)]
pub struct Decisao {
    pub categoria: String,
    pub acao: String,
    pub confianca: f64,
    pub precisa_acao: bool,
    pub resumo: String,
    pub motivo: String,
    /// O que o email pede de você (com prazo e valor), só quando precisa_acao.
    #[serde(default)]
    pub pedido: String,
    #[serde(default)]
    pub origem: String,
    #[serde(default)]
    pub aplicado: bool,
}

/// Que emails triar.
#[derive(Clone, PartialEq)]
pub enum Alvo {
    /// Os da caixa de entrada dos últimos N dias (0 = a caixa inteira).
    Dias(u32),
    /// Tudo que a IA pôs em Outros, na caixa ou arquivado, para tentar de novo.
    Outros,
    /// Reavalia emails já classificados nessa categoria, mantendo sua ação.
    Categoria(String),
}

/// A pasta onde os emails do alvo estão (os UIDs só valem dentro dela).
fn pasta_do_alvo(imap: &mut Imap, alvo: &Alvo) -> Result<String> {
    match alvo {
        Alvo::Dias(_) => Ok("INBOX".into()),
        Alvo::Outros | Alvo::Categoria(_) => imap.pasta_especial("\\All"),
    }
}

fn buscar_inbox(imap: &mut Imap, pasta: &str, alvo: &Alvo, limite: usize, con: &Connection, modo: Modo) -> Result<Vec<Email>> {
    imap.abrir(pasta, true)?;
    let mut uids = match alvo {
        Alvo::Dias(0) => imap.buscar("ALL")?,
        Alvo::Dias(dias) => imap.buscar_gmail(&format!("newer_than:{dias}d"))?,
        Alvo::Outros => imap.buscar_gmail("{label:Outros label:ia-outros}")?,
        Alvo::Categoria(cat) => {
            let mut encontrados = imap.buscar(&format!("X-GM-LABELS {}", rotulo_q(cat)))?;
            // Recupera mensagens indexadas nessa categoria quando a busca por
            // X-GM-LABELS do Gmail não as devolve (os IDs ainda são validados no Gmail).
            let ids = {
                let mut st = con.prepare(
                    "SELECT DISTINCT e.gmid FROM emails e LEFT JOIN feedback f ON f.gmid=e.gmid
                     WHERE e.categoria=? OR f.cat_real=?",
                )?;
                st.query_map([cat, cat], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for id in ids {
                encontrados.extend(imap.buscar_msgid(&id)?);
            }
            encontrados.sort_unstable();
            encontrados.dedup();
            encontrados
        }
    };
    uids.reverse(); // mais novos primeiro
    let mut novos = Vec::new();
    for lote in uids.chunks(50) {
        if novos.len() >= limite {
            break;
        }
        // primeiro só o id, para não baixar de novo o corpo do que já foi triado
        // e o que o modelo não conseguiu classificar volta para a fila
        let mut faltam = Vec::new();
        let mut anteriores = HashMap::new();
        for it in imap.fetch(lote, "(UID X-GM-MSGID)")? {
            let antes: Option<(i64, String, String, String, String, i64, bool, bool)> = con
                .query_row(
                    "SELECT e.aplicado, COALESCE(f.cat_real,e.categoria,''), COALESCE(e.motivo,''),
                            COALESCE(e.origem,''), COALESCE(f.acao_real,e.acao,''), e.precisa_acao,
                            f.gmid IS NOT NULL,
                            (EXISTS(SELECT 1 FROM regras r WHERE r.alvo=e.remetente AND r.categoria IS NOT NULL)
                             OR (NOT EXISTS(SELECT 1 FROM regras r WHERE r.alvo=e.remetente)
                                 AND EXISTS(SELECT 1 FROM regras r WHERE r.alvo='@'||e.dominio AND r.categoria IS NOT NULL)))
                     FROM emails e LEFT JOIN feedback f ON f.gmid=e.gmid WHERE e.gmid=?",
                    [it.texto("X-GM-MSGID")],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
                )
                .optional()?;
            let refazer = match &antes {
                None if matches!(&alvo, Alvo::Categoria(_)) => false,
                None => true,
                // O Gmail já limitou a busca ao marcador selecionado. Um feedback
                // antigo só bloqueia a IA; uma regra efetiva ainda deve ser aplicada.
                Some((_, _, _, _, _, _, corrigido, tem_regra)) if matches!(&alvo, Alvo::Categoria(_)) => {
                    !corrigido || *tem_regra
                }
                // em Outros por decisão da IA (não por correção ou regra sua): tenta de novo
                Some((_, cat, _, origem, _, _, _, _)) if matches!(&alvo, Alvo::Outros) => cat == "Outros" && !origem.starts_with("regra:"),
                Some((a, _, motivo, _, _, _, _, _)) => motivo.starts_with(FALHOU) || (*a == 0 && modo != Modo::Simulacao),
            };
            if refazer {
                if let Some((aplicado, cat, _, _, acao, precisa, _, _)) = antes {
                    if aplicado == 1 || matches!(&alvo, Alvo::Categoria(_)) {
                        let origem = match &alvo {
                            Alvo::Categoria(cat) => cat.clone(),
                            _ => cat,
                        };
                        anteriores.insert(it.uid(), (origem, acao, precisa != 0));
                    }
                }
                faltam.push(it.uid());
            }
        }
        if faltam.is_empty() {
            continue;
        }
        for it in imap.fetch(&faltam, "(UID X-GM-MSGID BODY.PEEK[])")? {
            let gmid = it.texto("X-GM-MSGID");
            let anterior = anteriores.remove(&it.uid());
            let Some(m) = mime::ler(it.corpo()) else { continue };
            let c = mime::cabecalho(&m);
            let (texto_com_anexos, anexos) = mime::texto_completo(&m, 20000);
            novos.push(Email {
                uid: it.uid(),
                dominio: c.de.rsplit('@').next().unwrap_or("").to_string(),
                remetente: c.de,
                nome: c.de_nome,
                assunto: c.assunto.chars().take(200).collect(),
                data: c.data,
                unsub: c.unsub,
                texto: mime::texto_curto(&m, 2500),
                documento_fiscal: evidencia_fiscal(&c.assunto, &texto_com_anexos, &anexos),
                gmid,
                cat_anterior: anterior.as_ref().map(|a| a.0.clone()),
                acao_anterior: anterior.as_ref().map(|a| a.1.clone()),
                precisa_acao_anterior: anterior.map(|a| a.2),
            });
        }
    }
    novos.truncate(limite);
    Ok(novos)
}

// ---------- IA ----------

/// Resposta "Nova" no schema: a IA pede uma categoria que ainda não existe.
const NOVA: &str = "Nova";

fn schema(cats: &[(String, String)]) -> Value {
    let mut nomes: Vec<&str> = cats.iter().map(|c| c.0.as_str()).collect();
    nomes.push(NOVA);
    json!({
        "type": "object",
        "properties": {
            "categoria": {"type": "string", "enum": nomes},
            "nova_categoria": {"type": "string"},
            "nova_descricao": {"type": "string"},
            "acao": {"type": "string", "enum": ACOES},
            "confianca": {"type": "number"},
            "precisa_acao": {"type": "boolean"},
            "resumo": {"type": "string"},
            "motivo": {"type": "string"},
            "pedido": {"type": "string"},
        },
        "required": ["categoria", "acao", "confianca", "precisa_acao", "resumo", "motivo", "pedido"],
    })
}

fn prompt_sistema(con: &Connection, lista: &[(String, String)]) -> Result<String> {
    let c = Config::carregar().unwrap_or_default();
    let (nome, perfil) = (c.nome_curto(), c.perfil_prompt());
    let cats: Vec<String> = lista.iter().map(|(k, v)| format!("- {k}: {v}")).collect();
    let mut st = con.prepare(
        // correções de categoria primeiro: são as que ensinam a separar
        "SELECT remetente, assunto, acao_ia, acao_real, cat_ia, cat_real FROM feedback
         ORDER BY cat_ia<>cat_real DESC, em DESC LIMIT 20",
    )?;
    let ex: Vec<String> = st
        .query_map([], |r| {
            let assunto: String = r.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok(format!(
                "- {} | \"{}\": você disse {}/{}, {nome} corrigiu para {}/{}",
                r.get::<_, String>(0)?,
                assunto.chars().take(80).collect::<String>(),
                r.get::<_, String>(2)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(5)?
            ))
        })?
        .collect::<Result<_, _>>()?;
    let ex = if ex.is_empty() { "(ainda nenhuma)".to_string() } else { ex.join("\n") };
    let idioma = c.idioma();
    // dicas que citam categorias de fábrica só valem onde elas existem
    // (numa instalação nova as categorias são as que a IA descobriu no correio)
    let tem = |n: &str| lista.iter().any(|(k, _)| k == n);
    let mut dicas: Vec<&str> = vec![];
    if tem("Dev e nuvem") && tem("Apps e ferramentas") {
        dicas.push("Google Play de desenvolvedor = Dev e nuvem; app do dia a dia = Apps e ferramentas.");
    }
    if tem("Compras/Notas fiscais") {
        dicas.push("Compras/Notas fiscais só pode ser usada se este email tiver evidência fiscal no assunto, corpo ou anexo (NF-e/NFe, nota fiscal, DANFE, chave de acesso, documento fiscal ou XML). Domínio da loja, histórico do remetente, regra aprendida e PDF genérico não são evidência; sem isso use Compras.");
    }
    if tem("Compras") && tem("Finanças") {
        dicas.push("Entrega concluída e rastreio de pedido = Compras/arquivar. Alerta de acesso de banco = Finanças/manter.");
    }
    let dicas = if dicas.is_empty() { String::new() } else { dicas.join("\n") + "\n" };
    Ok(format!(
        "Você faz a triagem do email pessoal de {nome}.
{perfil}

Categorias:
{cats}
\"Outros\" é o último recurso: se dá para saber o ramo de quem mandou (pelo domínio, pelo nome,
pela pesquisa ou pelo conteúdo), use a categoria desse ramo. Termos de uso, política de
privacidade e aviso de conta de um serviço vão para a categoria do serviço.
Prefira sempre uma categoria da lista. Só quando nenhuma serve bem e esse tipo de email
vai se repetir (um hobby, um curso, viagens, jogos), responda categoria \"{NOVA}\" com
nova_categoria (1 a 3 palavras, em {idioma}, genérica, como \"Jogos\" ou \"Viagens\";
nunca o nome de uma empresa) e nova_descricao (que tipo de email entra nela).

Ações:
- manter: ele precisa ou quer ver (pessoas reais, trabalho e estudos, projetos, cobranças, segurança de conta, códigos, entregas em andamento).
- arquivar: informativo que pode valer guardar mas não precisa de atenção (recibos, notificações, newsletters que ele lê às vezes).
- lixeira: propaganda e ruído sem valor futuro (ofertas, marketing, notificações repetitivas de redes sociais).
Na dúvida entre duas ações, escolha a mais conservadora (manter > arquivar > lixeira).
Seja consistente: se já há decisões anteriores para o mesmo remetente e o email é do mesmo tipo, repita a decisão.
{dicas}Quando vier \"Quem é a empresa\", use isso para saber o ramo do remetente e escolher a categoria
da lista que corresponde a esse ramo (uma loja vai para a de compras, um banco para a de finanças).
Se a pesquisa descreve uma plataforma de envio de email ou marketing, quem escreve é o cliente dela:
guie-se pelo nome do remetente e pelo conteúdo.
Quando vier \"Domínio conhecido\", use essa categoria, salvo se o email for claramente outro assunto.

precisa_acao = true só se o email pede algo dele (responder, pagar, enviar documento, prazo).
Alertas automáticos (vagas, newsletters, avisos de login, entregas) não pedem ação, salvo se disserem que algo está errado.
resumo: uma frase curta do que o email diz.
motivo: por que essa categoria e essa ação, em poucas palavras.
pedido: se precisa_acao, o que ele precisa fazer, começando pelo verbo e com prazo, valor ou
documento quando o email disser (ex.: \"Pagar o boleto de R$ 120 até 12/12\", \"Responder à Ana
se pode na quinta\"). Se precisa_acao = false, pedido fica vazio.
confianca: de 0 a 1.
Escreva resumo, motivo, pedido e nova_descricao sempre em {idioma}, mesmo quando o email está em outro idioma.

Correções recentes de {nome} (aprenda com elas):
{ex}",
        cats = cats.join("\n")
    ))
}

/// "Compras ×12, Promoções ×3": categorias já dadas a emails do mesmo domínio,
/// valendo a sua correção quando houver. Outros e falhas não contam.
fn historico_dominio(con: &Connection, base: &str) -> Option<String> {
    if base.is_empty() || ["gmail.com", "hotmail.com", "outlook.com", "yahoo.com", "icloud.com"].contains(&base) {
        return None;
    }
    let mut st = con
        .prepare(
            "SELECT COALESCE(f.cat_real, e.categoria) c, COUNT(*) n FROM emails e
             LEFT JOIN feedback f ON f.gmid = e.gmid
             WHERE (e.dominio = ?1 OR e.dominio LIKE '%.' || ?1)
               AND COALESCE(e.motivo,'') NOT LIKE 'modelo falhou%'
             GROUP BY c HAVING c <> 'Outros' ORDER BY n DESC LIMIT 3",
        )
        .ok()?;
    let v: Vec<String> = st
        .query_map([base], |r| Ok(format!("{} ×{}", r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    Some(v.join(", ")).filter(|s| !s.is_empty())
}

/// O que se sabe de quem mandou: a categoria que você já dava ao domínio e uma
/// pesquisa na web sobre a empresa. Remetente pessoa (Gmail, Outlook) fica sem.
fn sobre_remetente(con: &Connection, e: &Email) -> String {
    let base = crate::empresas::base(&e.dominio);
    // domínio que você mesmo pôs em `dominios`: vale sem pesquisar na web
    if let Some(c) = Config::carregar().ok().and_then(|c| c.categoria_do_dominio(&base)) {
        return format!("Você separou este domínio na categoria {c}: use essa, salvo se o email for claramente outro assunto.\n");
    }
    let mut s = String::new();
    if let Some(h) = historico_dominio(con, &base) {
        s += &format!("Categorias que outros emails deste domínio ({base}) já receberam: {h}\n");
    }
    // a lista de fábrica só serve se você tem a categoria que ela cita
    let semente = crate::empresas::categoria_semente(&base)
        .filter(|c| lista_categorias(con).is_ok_and(|l| l.iter().any(|(n, _)| n == c)));
    if !automatico(&e.remetente, e.unsub) && semente.is_none() {
        return s;
    }
    if let Some(c) = semente {
        s += &format!("Domínio conhecido, costuma ser da categoria: {c}\n");
    }
    match crate::empresas::descrever(con, &e.dominio) {
        Ok(Some(d)) => s += &format!("Quem é a empresa (pesquisa na web pelo domínio): {d}\n"),
        Ok(None) => {}
        Err(ex) => log(format!("  pesquisa de {} falhou: {ex}", e.dominio)),
    }
    s
}

/// `None` quando o modelo não respondeu: o email fica para a próxima triagem.
fn classificar(con: &Connection, modelo: &str, e: &Email, nesta_rodada: &[String]) -> Result<Option<Decisao>> {
    let mut st = con.prepare("SELECT acao, categoria FROM emails WHERE remetente=? AND COALESCE(motivo,'')<>? ORDER BY id DESC LIMIT 3")?;
    let hist: Vec<String> = st
        .query_map([&e.remetente, FALHOU], |r| Ok(format!("{}/{}", r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<_, _>>()?;
    let ant: Vec<String> = nesta_rodada.iter().chain(&hist).take(3).cloned().collect();
    let h = if ant.is_empty() { "nenhum".to_string() } else { ant.join(", ") };
    // o idioma de novo no fim: modelo pequeno tende a responder no idioma do email
    let idioma = Config::carregar().unwrap_or_default().idioma();
    let user = format!(
        "De: {} <{}>\nAssunto: {}\nLista com descadastro: {}\nDecisões anteriores para este remetente: {h}\n{}\n{}\n\n(resumo, motivo e pedido em {idioma})",
        e.nome,
        e.remetente,
        e.assunto,
        if e.unsub { "sim" } else { "não" },
        sobre_remetente(con, e),
        e.texto
    );
    #[derive(Deserialize)]
    struct Resposta {
        #[serde(flatten)]
        d: Decisao,
        #[serde(default)]
        nova_categoria: String,
        #[serde(default)]
        nova_descricao: String,
    }
    let lista = lista_categorias(con)?;
    let (sis, sch) = (prompt_sistema(con, &lista)?, schema(&lista));
    if std::env::var_os("SELO_DEBUG").is_some() {
        log(format!("--- sistema ---\n{sis}\n--- usuário ---\n{user}\n---"));
    }
    for tentativa in 1..=2 {
        let r = ia::chat(modelo, &[ia::sistema(sis.clone()), ia::usuario(user.clone())], Some(&sch), 0.1)
            .inspect(|t| {
                if std::env::var_os("SELO_DEBUG").is_some() {
                    log(format!("--- resposta ---\n{t}"));
                }
            })
            .and_then(|t| Ok(serde_json::from_str::<Resposta>(&t)?));
        match r {
            Ok(Resposta { mut d, nova_categoria, nova_descricao }) => {
                d.confianca = d.confianca.clamp(0.0, 1.0);
                if d.categoria == NOVA {
                    d.categoria = match criar_categoria(con, &nova_categoria, &nova_descricao, true)? {
                        Some(c) => {
                            if !lista.iter().any(|(n, _)| *n == c) {
                                log(format!("  nova categoria: {c} ({})", nova_descricao.trim()));
                            }
                            c
                        }
                        None => "Outros".into(),
                    };
                }
                return Ok(Some(d));
            }
            Err(ex) => log(format!("  falha no modelo ({ex:#}), tentativa {tentativa}")),
        }
    }
    Ok(None)
}

struct Regra {
    alvo: String,
    acao: String,
    categoria: Option<String>,
    origem: String,
}

fn regra_para(con: &Connection, e: &Email) -> Result<Option<Regra>> {
    let mut st = con.prepare("SELECT alvo, acao, categoria, origem FROM regras WHERE alvo=?")?;
    for alvo in [e.remetente.clone(), format!("@{}", e.dominio)] {
        let r = st
            .query_row([&alvo], |r| {
                Ok(Regra { alvo: r.get(0)?, acao: r.get(1)?, categoria: r.get(2)?, origem: r.get(3)? })
            })
            .optional()?;
        if r.is_some() {
            return Ok(r);
        }
    }
    Ok(None)
}

static RE_AUTOMATICO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(no-?reply|nao-?responda|naoresponda|notifica|news|marketing|mkt|promo|ofertas|mailer|bounce|info@|contato@|updates?@)",
    )
    .unwrap()
});

/// Remetente de máquina (lista, noreply...)? Só esses podem ir à lixeira pela IA.
pub fn automatico(remetente: &str, tem_unsub: bool) -> bool {
    tem_unsub || RE_AUTOMATICO.is_match(remetente)
}

/// Rebaixa lixeira insegura para arquivar.
fn travas(c: &Config, e: &Email, mut d: Decisao) -> Decisao {
    if d.acao != "lixeira" || d.origem.starts_with("regra:manual") || d.origem.starts_with("regra:correcao") {
        return d;
    }
    let mut problemas = Vec::new();
    if c.protegida(&d.categoria) {
        problemas.push(format!("categoria protegida {}", d.categoria));
    }
    if !automatico(&e.remetente, e.unsub) {
        problemas.push("parece pessoa real".into());
    }
    if d.origem == "ia" && d.confianca < c.confianca_lixeira {
        problemas.push(format!("confiança {:.2}", d.confianca));
    }
    if !problemas.is_empty() {
        d.acao = "arquivar".into();
        d.motivo += &format!(" [trava: {}]", problemas.join(", "));
    }
    d
}

// ---------- revisar o que pede ação ----------

/// Refaz só a parte "pede ação" dos emails que a triagem efetiva deixou na caixa
/// marcados assim: pergunta de novo ao modelo o que cada um pede e se pede mesmo.
/// Nunca mexe no Gmail nem em categoria e ação. Sem `executar`, só mostra.
pub fn revisar_pedidos(executar: bool, limite: Option<usize>, modelo: Option<String>, lixeira: bool) -> Result<()> {
    let mut c = Config::carregar()?;
    if let Some(m) = modelo {
        c.modelo_triagem = m;
    }
    let con = banco::abrir()?;
    let mut st = con.prepare(
        "SELECT e.gmid FROM emails e LEFT JOIN feedback f ON f.gmid = e.gmid
         WHERE e.precisa_acao = 1 AND COALESCE(f.acao_real, e.acao) = 'manter'
         ORDER BY e.data DESC LIMIT ?",
    )?;
    let gmids: Vec<String> =
        st.query_map([limite.unwrap_or(usize::MAX).min(i64::MAX as usize) as i64], |r| r.get(0))?.collect::<Result<_, _>>()?;
    // baixa tudo antes: o Gmail derruba a conexão parada enquanto o modelo pensa
    let mut imap = config::conectar()?;
    let todos = imap.pasta_especial("\\All")?;
    imap.abrir(&todos, true)?;
    let mut emails = Vec::new();
    let mut sumidos = Vec::new();
    for gmid in &gmids {
        if lixeira {
            if imap.buscar_msgid(gmid)?.is_empty() {
                sumidos.push(gmid.clone());
            }
            continue;
        }
        let Some(&uid) = imap.buscar_msgid(gmid)?.last() else {
            sumidos.push(gmid.clone());
            continue;
        };
        let Some(it) = imap.fetch(&[uid], "(UID BODY.PEEK[])")?.into_iter().next() else { continue };
        let Some(m) = mime::ler(it.corpo()) else { continue };
        let h = mime::cabecalho(&m);
        let (texto_com_anexos, anexos) = mime::texto_completo(&m, 20000);
        emails.push(Email {
            uid,
            gmid: gmid.clone(),
            dominio: h.de.rsplit('@').next().unwrap_or("").to_string(),
            remetente: h.de,
            nome: h.de_nome,
            assunto: h.assunto.chars().take(200).collect(),
            data: h.data,
            unsub: h.unsub,
            texto: mime::texto_curto(&m, 2500),
            documento_fiscal: evidencia_fiscal(&h.assunto, &texto_com_anexos, &anexos),
            cat_anterior: None,
            acao_anterior: None,
            precisa_acao_anterior: None,
        });
    }
    if lixeira {
        // fora de Todos os emails só sobra Lixeira, Spam ou apagado de vez; conta cada um
        let mut onde = Vec::new();
        for flag in ["\\Trash", "\\Junk"] {
            let pasta = imap.pasta_especial(flag)?;
            imap.abrir(&pasta, true)?;
            let mut n = 0;
            for gmid in &sumidos {
                n += usize::from(!imap.buscar_msgid(gmid)?.is_empty());
            }
            onde.push(n);
        }
        imap.sair();
        let apagados = sumidos.len().saturating_sub(onde[0] + onde[1]);
        log(format!(
            "{} marcados \"pede ação\": {} fora da caixa e de Todos os emails ({} na Lixeira, {} no Spam, {apagados} apagados de vez).",
            gmids.len(),
            sumidos.len(),
            onde[0],
            onde[1]
        ));
        if executar {
            for gmid in &sumidos {
                con.execute("UPDATE emails SET precisa_acao=0, pedido=NULL WHERE gmid=?", [gmid])?;
            }
            log(format!("Marca limpa em {} emails. Gmail não mudou.", sumidos.len()));
        } else {
            log("Simulação: nada foi gravado; rode com --executar para limpar.");
        }
        return Ok(());
    }
    imap.sair();
    let total = emails.len();
    if !sumidos.is_empty() {
        log(format!(
            "{} de {} marcados não estão mais no Gmail (fora de Todos os emails); ficam como estão. `--lixeira` limpa esses.",
            sumidos.len(),
            gmids.len()
        ));
    }
    log(format!(
        "{total} emails marcados como \"pede ação\" para revisar ({}; modelo {}). Gmail, categoria e ação não mudam.",
        if executar { "gravando o resultado" } else { "simulação: nada é gravado" },
        c.modelo_triagem
    ));
    let (mut seguem, mut deixam, mut divididos) = (0, 0, 0);
    for (n, e) in emails.iter().enumerate() {
        let mut votos = Vec::with_capacity(VOTOS);
        for _ in 0..VOTOS {
            votos.push(classificar(&con, &c.modelo_triagem, e, &[])?);
        }
        let (precisa, pedido) = match apurar(&votos) {
            Veredito::Pede(p) => {
                seguem += 1;
                log(format!("[{}/{total}] pede       {} — {}", n + 1, if p.is_empty() { "(sem pedido)" } else { &p }, e.assunto));
                (true, p)
            }
            Veredito::NaoPede => {
                deixam += 1;
                log(format!("[{}/{total}] não pede   {} ({})", n + 1, e.assunto, e.remetente));
                (false, String::new())
            }
            Veredito::Dividido { sim, nao, falhas } => {
                divididos += 1;
                log(format!("[{}/{total}] dividido   {sim} pede, {nao} não, {falhas} falhas; fica como está: {}", n + 1, e.assunto));
                continue;
            }
        };
        if executar {
            con.execute(
                "UPDATE emails SET precisa_acao=?, pedido=NULLIF(?,'') WHERE gmid=?",
                params![precisa as i64, pedido, e.gmid],
            )?;
        }
    }
    log(format!(
        "Fim ({VOTOS} votos por email, só vale unânime): {seguem} seguem pedindo ação, {deixam} deixariam de pedir, {divididos} divididos ficam como estão.{}",
        if executar { "" } else { " Nada foi gravado; rode com --executar para gravar." }
    ));
    Ok(())
}

/// Quantas vezes `selo pede-acao` pergunta ao modelo sobre cada email.
const VOTOS: usize = 3;

#[derive(Debug, PartialEq)]
enum Veredito {
    Pede(String),
    NaoPede,
    Dividido { sim: usize, nao: usize, falhas: usize },
}

/// Só muda alguma coisa quando todos os votos concordam; uma falha do modelo
/// conta como discordância. O pedido é o primeiro não vazio entre os votos.
fn apurar(votos: &[Option<Decisao>]) -> Veredito {
    let sim = votos.iter().flatten().filter(|d| d.precisa_acao).count();
    let nao = votos.iter().flatten().filter(|d| !d.precisa_acao).count();
    let falhas = votos.len() - sim - nao;
    if votos.is_empty() || falhas > 0 || (sim > 0 && nao > 0) {
        return Veredito::Dividido { sim, nao, falhas };
    }
    if nao > 0 {
        return Veredito::NaoPede;
    }
    let pedido = votos
        .iter()
        .flatten()
        .map(|d| d.pedido.trim().trim_end_matches('.').chars().take(200).collect::<String>())
        .find(|p| !p.is_empty())
        .unwrap_or_default();
    Veredito::Pede(pedido)
}

// ---------- triagem ----------

pub fn triar(alvo: Option<Alvo>, limite: Option<usize>) -> Result<()> {
    let c = Config::carregar()?;
    let con = banco::abrir()?;
    let alvo = alvo.unwrap_or(Alvo::Dias(c.dias));
    if let Alvo::Categoria(nome) = &alvo
        && !categorias()?.contains(nome)
    {
        return Err(ErroUso(format!("categoria inexistente: {nome}")).into());
    }
    let mut imap = config::conectar()?;
    // instalação nova: as categorias nascem dos seus marcadores e do seu correio
    if crate::descoberta::precisa(&con) {
        crate::descoberta::descobrir(&con, &mut imap)?;
    }
    let pasta = pasta_do_alvo(&mut imap, &alvo)?;
    let emails = buscar_inbox(&mut imap, &pasta, &alvo, limite.unwrap_or(c.limite), &con, c.modo)?;
    // o Gmail derruba conexão parada; a IA leva minutos, então cada lote abre a sua
    imap.sair();
    log(format!("{} emails para triar (modo {}, modelo {})", emails.len(), c.modo.nome(), c.modelo_triagem));

    let mut lote: Vec<(Email, Decisao)> = Vec::new();
    let mut cont: HashMap<String, usize> = HashMap::new();
    let mut vistos: HashMap<String, Vec<String>> = HashMap::new();
    let total = emails.len();
    let persistir = !matches!(&alvo, Alvo::Categoria(_)) || c.modo == Modo::Executar;
    let (mut seguidas, mut puladas) = (0, 0);
    for (n, e) in emails.into_iter().enumerate() {
        let por_categoria = matches!(&alvo, Alvo::Categoria(_));
        // Reclassificar também respeita a regra efetiva do remetente. A ação
        // continuará preservada abaixo, mas a categoria da regra guia o destino.
        let r = regra_para(&con, &e)?;
        let d = match r {
            Some(r) if por_categoria && r.categoria.is_some() => Decisao {
                categoria: r.categoria.unwrap_or_else(|| "Outros".into()),
                // Reclassificação altera a categoria, preservando a ação anterior.
                acao: "manter".into(),
                confianca: 1.0,
                precisa_acao: false,
                resumo: e.assunto.clone(),
                motivo: format!("regra {}", r.alvo),
                pedido: String::new(),
                origem: format!("regra:{}", r.origem),
                aplicado: false,
            },
            Some(r) if r.acao == "lixeira" || r.acao == "arquivar" => Decisao {
                categoria: r.categoria.clone().unwrap_or_else(|| "Outros".into()),
                acao: r.acao.clone(),
                confianca: 1.0,
                precisa_acao: false,
                resumo: e.assunto.clone(),
                motivo: format!("regra {}", r.alvo),
                pedido: String::new(),
                origem: format!("regra:{}", r.origem),
                aplicado: false,
            },
            r => {
                let previas = vistos.get(&e.remetente).cloned().unwrap_or_default();
                let Some(mut d) = classificar(&con, &c.modelo_triagem, &e, &previas)? else {
                    // não grava nada: o email continua na fila para a próxima triagem
                    log(format!("[{}/{total}] pulado   (modelo falhou) {}", n + 1, e.remetente));
                    (seguidas, puladas) = (seguidas + 1, puladas + 1);
                    if seguidas >= FALHAS_SEGUIDAS {
                        log(format!("O modelo falhou {FALHAS_SEGUIDAS} vezes seguidas (o Ollama caiu?). Parando; o resto fica para a próxima."));
                        break;
                    }
                    continue;
                };
                seguidas = 0;
                d.origem = "ia".into();
                if let Some(r) = r {
                    // regra de manter: mantém e respeita a categoria
                    d.acao = "manter".into();
                    d.origem = format!("regra:{}", r.origem);
                    if let Some(cat) = r.categoria {
                        d.categoria = cat;
                    }
                }
                d
            }
        };
        let mut d = if por_categoria {
            let mut d = d;
            if let Some(acao) = &e.acao_anterior { d.acao = acao.clone(); }
            if let Some(precisa) = e.precisa_acao_anterior { d.precisa_acao = precisa; }
            d
        } else {
            travas(&c, &e, d)
        };
        // pedido só faz sentido quando o email pede algo; o modelo às vezes preenche à toa
        d.pedido = if d.precisa_acao { d.pedido.trim().trim_end_matches('.').chars().take(200).collect() } else { String::new() };
        if d.categoria == "Compras/Notas fiscais" && !e.documento_fiscal {
            d.categoria = "Compras".into();
            d.motivo.push_str(" [sem evidência fiscal no email; mantido em Compras]");
        }
        vistos.entry(e.remetente.clone()).or_default().insert(0, format!("{}/{}", d.acao, d.categoria));
        log(format!(
            "[{}/{total}] {:8} {:16} {:35} {}",
            n + 1,
            d.acao,
            d.categoria.chars().take(16).collect::<String>(),
            e.remetente.chars().take(35).collect::<String>(),
            e.assunto.chars().take(50).collect::<String>()
        ));
        *cont.entry(d.acao.clone()).or_default() += 1;
        lote.push((e, d));
        if lote.len() >= LOTE {
            fechar_lote(&c, &con, &pasta, &mut lote, persistir)?;
        }
    }
    fechar_lote(&c, &con, &pasta, &mut lote, persistir)?;

    let cont: Vec<String> = ACOES.iter().map(|a| format!("{a}: {}", cont.get(*a).unwrap_or(&0))).collect();
    log(format!(
        "Pronto: {}{}{}",
        cont.join(", "),
        if puladas > 0 { format!(", sem classificar (ficam para a próxima): {puladas}") } else { String::new() },
        if c.modo != Modo::Executar { "  (simulação: nada mudou no Gmail)" } else { "" }
    ));
    Ok(())
}

/// De quantos em quantos emails a triagem aplica no Gmail e grava no banco.
const LOTE: usize = 20;

/// Aplica o lote no Gmail (no modo executar), com conexão nova, e grava no banco.
/// Se o Gmail falhar mesmo depois de reconectar, grava como não aplicado: esses
/// emails voltam na próxima triagem, e o trabalho da IA não se perde.
fn fechar_lote(c: &Config, con: &Connection, pasta: &str, lote: &mut Vec<(Email, Decisao)>, persistir: bool) -> Result<()> {
    if lote.is_empty() {
        return Ok(());
    }
    if c.modo == Modo::Executar {
        let mut ok = false;
        for tentativa in 1..=2 {
            let r = config::conectar().and_then(|mut imap| {
                let r = aplicar(&mut imap, pasta, lote);
                imap.sair();
                r
            });
            match r {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => log(format!("  Gmail falhou ao aplicar o lote ({e:#}), tentativa {tentativa}")),
            }
        }
        if !ok {
            for (_, d) in lote.iter_mut() {
                d.aplicado = false;
            }
        }
    }
    if persistir { gravar(con, lote)?; }
    lote.clear();
    Ok(())
}

fn gravar(con: &Connection, decisoes: &[(Email, Decisao)]) -> Result<()> {
    let agora = config::agora();
    for (e, d) in decisoes {
        con.execute(
            "INSERT INTO emails (gmid, remetente, nome, dominio, assunto, data, categoria,
            acao, confianca, resumo, precisa_acao, motivo, origem, aplicado, processado_em, pedido)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,NULLIF(?16,''))
            ON CONFLICT(gmid) DO UPDATE SET categoria=excluded.categoria, acao=excluded.acao,
            confianca=excluded.confianca, resumo=excluded.resumo, precisa_acao=excluded.precisa_acao,
            motivo=excluded.motivo, origem=excluded.origem, aplicado=excluded.aplicado,
            processado_em=excluded.processado_em,
            -- reclassificar por regra não pergunta o pedido: se ainda pede ação, fica o que já se sabia
            pedido=CASE WHEN excluded.precisa_acao=0 THEN NULL ELSE COALESCE(excluded.pedido, emails.pedido) END",
            params![
                e.gmid, e.remetente, e.nome, e.dominio, e.assunto, e.data, d.categoria, d.acao,
                d.confianca, d.resumo, d.precisa_acao as i64, d.motivo, d.origem, d.aplicado as i64, agora, d.pedido
            ],
        )?;
    }
    Ok(())
}

fn aplicar(imap: &mut Imap, pasta: &str, decisoes: &mut [(Email, Decisao)]) -> Result<()> {
    imap.abrir(pasta, false)?;
    let lixeira = imap.pasta_especial("\\Trash")?;
    let mut cats: Vec<&str> = decisoes.iter().map(|(_, d)| d.categoria.as_str()).collect();
    cats.sort_unstable();
    cats.dedup();
    for cat in cats {
        imap.criar(&rotulo(cat))?;
    }
    for (e, d) in decisoes.iter_mut() {
        let u = [e.uid];
        if let Some(antiga) = e.cat_anterior.as_deref().filter(|a| *a != d.categoria) {
            imap.store(&u, "-X-GM-LABELS", &format!("({})", rotulo_q(&rotulo(antiga))))?;
        }
        let mut ok = imap.store(&u, "+X-GM-LABELS", &format!("({})", rotulo_q(&rotulo(&d.categoria))))?;
        if d.acao == "arquivar" {
            ok = imap.store(&u, "-X-GM-LABELS", "(\\Inbox)")?;
        } else if d.acao == "lixeira" {
            ok = imap.mover(&u, &lixeira)?;
        }
        d.aplicado = ok;
        if !ok {
            log(format!("  não consegui aplicar {} em {}", d.acao, e.remetente));
        }
    }
    Ok(())
}

/// Aplica no Gmail uma correção feita pelo painel (só para emails já aplicados).
pub fn mover_no_gmail(gmid: &str, acao: &str, cat_antiga: &str, cat_nova: Option<&str>) -> Result<String> {
    let mut imap = config::conectar()?;
    let r = (|| -> Result<String> {
        let allmail = imap.pasta_especial("\\All")?;
        let lixeira = imap.pasta_especial("\\Trash")?;
        imap.abrir(&lixeira, false)?;
        if let Some(&u) = imap.buscar_msgid(gmid)?.first() {
            if acao == "lixeira" {
                return Ok("já estava na lixeira".into());
            }
            imap.mover(&[u], "INBOX")?; // tira da lixeira
        }
        imap.abrir(&allmail, false)?;
        let Some(&u) = imap.buscar_msgid(gmid)?.first() else {
            return Ok("email não encontrado (apagado de vez?)".into());
        };
        if let Some(nova) = cat_nova.filter(|n| *n != cat_antiga) {
            imap.store(&[u], "-X-GM-LABELS", &format!("({})", rotulo_q(&rotulo(cat_antiga))))?;
            imap.criar(&rotulo(nova))?;
            imap.store(&[u], "+X-GM-LABELS", &format!("({})", rotulo_q(&rotulo(nova))))?;
        }
        match acao {
            "manter" => imap.store(&[u], "+X-GM-LABELS", "(\\Inbox)")?,
            "arquivar" => imap.store(&[u], "-X-GM-LABELS", "(\\Inbox)")?,
            "lixeira" => imap.mover(&[u], &lixeira)?,
            _ => bail!("ação desconhecida"),
        };
        Ok("aplicado no Gmail".into())
    })();
    imap.sair();
    r
}

// ---------- comandos manuais ----------

pub fn corrigir(id: i64, acao: &str, cat: Option<&str>) -> Result<String> {
    validar(acao, cat)?;
    let con = banco::abrir()?;
    let r = con
        .query_row(
            "SELECT gmid, remetente, assunto, acao, categoria FROM emails WHERE id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?)),
        )
        .optional()?;
    let Some((gmid, rem, assunto, acao_ia, cat_ia)) = r else {
        return Err(ErroUso(format!("email #{id} não existe")).into());
    };
    let cat_real = cat.unwrap_or(&cat_ia);
    con.execute(
        "INSERT OR REPLACE INTO feedback VALUES (?,?,?,?,?,?,?,?)",
        params![gmid, rem, assunto, acao_ia, acao, cat_ia, cat_real, config::agora()],
    )?;
    crate::aprendizado::recalcular_regras(&con)?;
    let regra: (String, Option<String>, String) = con.query_row(
        "SELECT acao, categoria, origem FROM regras WHERE alvo=?",
        [&rem],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(format!("Anotado: {rem}. Regra efetiva: {}/{} ({})", regra.0, regra.1.as_deref().unwrap_or("sem categoria"), regra.2))
}

pub fn criar_regra(alvo: &str, acao: &str, cat: Option<&str>) -> Result<String> {
    validar(acao, cat)?;
    let alvo = alvo.trim().to_lowercase();
    if alvo.is_empty() {
        return Err(ErroUso("faltou o remetente ou @domínio".into()).into());
    }
    banco::abrir()?.execute(
        "INSERT OR REPLACE INTO regras VALUES (?,?,?,?,?,?)",
        params![alvo, acao, cat, "manual", 0, config::agora()],
    )?;
    Ok(format!("Regra: {alvo} -> {acao}{}", cat.map(|c| format!("/{c}")).unwrap_or_default()))
}

pub fn apagar_regra(alvo: &str) -> Result<()> {
    banco::abrir()?.execute("DELETE FROM regras WHERE alvo=?", [alvo])?;
    Ok(())
}

pub fn listar_regras() -> Result<()> {
    let con = banco::abrir()?;
    for r in banco::linhas(&con, "SELECT * FROM regras ORDER BY origem, alvo", [])? {
        println!(
            "{:9} {:8} {:16} {}",
            r["origem"].as_str().unwrap_or(""),
            r["acao"].as_str().unwrap_or(""),
            r["categoria"].as_str().unwrap_or("-"),
            r["alvo"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

pub fn status() -> Result<()> {
    let c = Config::carregar()?;
    let con = banco::abrir()?;
    println!("Modo: {}  Modelo: {}", c.modo.nome(), c.modelo_triagem);
    println!("Dados: {}", config::dir_dados().display());
    for (nome, q) in [
        ("emails triados", "SELECT COUNT(*) FROM emails"),
        ("aplicados no Gmail", "SELECT COUNT(*) FROM emails WHERE aplicado=1"),
        ("correções suas", "SELECT COUNT(*) FROM feedback"),
        ("regras", "SELECT COUNT(*) FROM regras"),
    ] {
        println!("{nome}: {}", banco::contar(&con, q));
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn email(rem: &str, unsub: bool) -> Email {
        Email {
            uid: 1,
            gmid: "1".into(),
            remetente: rem.into(),
            nome: String::new(),
            dominio: rem.rsplit('@').next().unwrap().into(),
            assunto: "x".into(),
            data: String::new(),
            unsub,
            texto: String::new(),
            documento_fiscal: false,
            cat_anterior: None,
            acao_anterior: None,
            precisa_acao_anterior: None,
        }
    }

    fn lixo(cat: &str, conf: f64, origem: &str) -> Decisao {
        Decisao {
            categoria: cat.into(),
            acao: "lixeira".into(),
            confianca: conf,
            precisa_acao: false,
            resumo: String::new(),
            motivo: "m".into(),
            pedido: String::new(),
            origem: origem.into(),
            aplicado: false,
        }
    }

    #[test]
    fn votacao_so_vale_unanime() {
        let voto = |precisa: bool, pedido: &str| {
            Some(Decisao {
                categoria: "Compras".into(),
                acao: "manter".into(),
                confianca: 0.9,
                precisa_acao: precisa,
                resumo: String::new(),
                motivo: String::new(),
                pedido: pedido.into(),
                origem: String::new(),
                aplicado: false,
            })
        };
        assert_eq!(apurar(&[voto(false, ""), voto(false, ""), voto(false, "")]), Veredito::NaoPede);
        assert_eq!(
            apurar(&[voto(true, ""), voto(true, "Pagar o boleto até 12/12."), voto(true, "outro")]),
            Veredito::Pede("Pagar o boleto até 12/12".into())
        );
        assert_eq!(
            apurar(&[voto(true, "x"), voto(false, ""), voto(false, "")]),
            Veredito::Dividido { sim: 1, nao: 2, falhas: 0 }
        );
        assert_eq!(apurar(&[voto(false, ""), None, voto(false, "")]), Veredito::Dividido { sim: 0, nao: 2, falhas: 1 });
        assert_eq!(apurar(&[]), Veredito::Dividido { sim: 0, nao: 0, falhas: 0 });
    }

    #[test]
    fn pedido_sobrevive_a_reclassificacao_e_some_sem_acao() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE emails (id INTEGER PRIMARY KEY AUTOINCREMENT, gmid TEXT UNIQUE, remetente TEXT, nome TEXT,
             dominio TEXT, assunto TEXT, data TEXT, categoria TEXT, acao TEXT, confianca REAL, resumo TEXT,
             precisa_acao INTEGER DEFAULT 0, motivo TEXT, origem TEXT, aplicado INTEGER DEFAULT 0, processado_em TEXT, pedido TEXT);",
        )
        .unwrap();
        let pedido = |con: &Connection| con.query_row("SELECT pedido FROM emails", [], |r| r.get::<_, Option<String>>(0)).unwrap();
        let mut d = lixo("Finanças", 1.0, "ia");
        (d.acao, d.precisa_acao, d.pedido) = ("manter".into(), true, "Pagar o boleto de R$ 120 até 12/12".into());
        gravar(&con, &[(email("a@banco.com", false), d.clone())]).unwrap();
        assert_eq!(pedido(&con).as_deref(), Some("Pagar o boleto de R$ 120 até 12/12"));
        // reclassificado por regra: continua pedindo ação, mas sem pedido novo
        d.pedido = String::new();
        gravar(&con, &[(email("a@banco.com", false), d.clone())]).unwrap();
        assert_eq!(pedido(&con).as_deref(), Some("Pagar o boleto de R$ 120 até 12/12"));
        // deixou de pedir ação: o pedido some
        d.precisa_acao = false;
        gravar(&con, &[(email("a@banco.com", false), d)]).unwrap();
        assert_eq!(pedido(&con), None);
    }

    #[test]
    fn cria_categoria_sem_duplicar() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE categorias (nome TEXT PRIMARY KEY, descricao TEXT, origem TEXT, em TEXT);
            INSERT INTO categorias VALUES ('Promoções','ofertas','fixa','0');").unwrap();
        assert_eq!(criar_categoria(&con, "jogos", "Steam, Epic", true).unwrap().as_deref(), Some("Jogos"));
        assert_eq!(criar_categoria(&con, "  JOGOS ", "", true).unwrap().as_deref(), Some("Jogos"));
        assert_eq!(criar_categoria(&con, "promocoes", "", true).unwrap().as_deref(), Some("Promoções"));
        assert_eq!(criar_categoria(&con, "IA/x", "", true).unwrap(), None);
        assert_eq!(criar_categoria(&con, "Nova", "", true).unwrap(), None);
        assert_eq!(criar_categoria(&con, "ab", "", true).unwrap(), None);
        for i in 0..20 {
            criar_categoria(&con, &format!("Cat {i}"), "", true).unwrap();
        }
        assert_eq!(banco::contar(&con, "SELECT COUNT(*) FROM categorias WHERE origem='ia'"), MAX_CRIADAS_PELA_IA);
        assert!(criar_categoria(&con, "Minha", "", false).unwrap().is_some()); // você não tem limite
    }

    #[test]
    fn trava_protege_pessoa_e_categoria() {
        let c = Config::default();
        let d = travas(&c, &email("ana@gmail.com", false), lixo("Promoções", 0.99, "ia"));
        assert_eq!(d.acao, "arquivar");
        assert!(d.motivo.contains("pessoa real"));
        let d = travas(&c, &email("news@loja.com", true), lixo("Finanças", 0.99, "ia"));
        assert_eq!(d.acao, "arquivar");
        let d = travas(&c, &email("news@loja.com", true), lixo("Promoções", 0.5, "ia"));
        assert_eq!(d.acao, "arquivar");
        let d = travas(&c, &email("news@loja.com", true), lixo("Promoções", 0.95, "ia"));
        assert_eq!(d.acao, "lixeira");
        let d = travas(&c, &email("ana@gmail.com", false), lixo("Pessoal", 1.0, "regra:manual"));
        assert_eq!(d.acao, "lixeira");
    }
}
