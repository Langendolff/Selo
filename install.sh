#!/bin/sh
# Instalador do Selo para Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/Langendolff/Selo/main/install.sh | sh
#
# Baixa o binário pronto da última versão, cria o atalho no menu, instala o Ollama
# (se você deixar) e baixa o modelo de IA que cabe na memória deste computador.
# Nada aqui pede a senha do Gmail: isso fica para a primeira vez que você abre o Selo.
#
#   sh install.sh --compilar   compila a partir desta pasta (precisa de Rust)
#   sh install.sh --remover    tira o Selo (seus dados em ~/.local/share/selo ficam)
#   sh install.sh --sim        responde sim a tudo (sem perguntas)

set -eu

REPO="${SELO_REPO:-Langendolff/Selo}"
BIN="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONES="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
SYSTEMD="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

MODO=baixar
SIM=0
for a in "$@"; do
    case "$a" in
        --compilar) MODO=compilar ;;
        --remover) MODO=remover ;;
        --sim|-y) SIM=1 ;;
        *) echo "opção desconhecida: $a" >&2; exit 2 ;;
    esac
done

azul() { printf '\033[1;34m%s\033[0m\n' "$*"; }
aviso() { printf '\033[1;33m%s\033[0m\n' "$*"; }
erro() { printf '\033[1;31merro: %s\033[0m\n' "$*" >&2; exit 1; }

# Pergunta sim/não. Lê do terminal mesmo rodando por `curl | sh`.
# $1 = pergunta, $2 = padrão (s ou n). Sem terminal, vale o padrão.
pergunta() {
    [ "$SIM" = 1 ] && return 0
    if [ "$2" = s ]; then op="[S/n]"; else op="[s/N]"; fi
    r=""
    # testa o terminal num subshell: no dash, um `exec` com redirecionamento que falha
    # derruba o script inteiro, e sem terminal (ssh sem -t, CI) abrir /dev/tty falha
    if (: </dev/tty) 2>/dev/null; then
        printf '%s %s ' "$1" "$op"
        read -r r </dev/tty || r=""
    fi
    case "${r:-$2}" in s|S|sim|y|Y) return 0 ;; *) return 1 ;; esac
}

[ "$(uname -s)" = Linux ] || erro "por enquanto o Selo roda só no Linux."

if [ "$MODO" = remover ]; then
    systemctl --user disable --now selo.timer 2>/dev/null || true
    rm -f "$BIN/selo" "$APPS/selo.desktop" "$ICONES/selo.svg" "$SYSTEMD/selo.service" "$SYSTEMD/selo.timer"
    systemctl --user daemon-reload 2>/dev/null || true
    azul "Selo removido. Seus dados continuam em ~/.local/share/selo e a senha em ~/.config/selo."
    exit 0
fi

# ---------- WebKitGTK (a janela do app) ----------
tem_webkit() {
    ldconfig -p 2>/dev/null | grep -q 'libwebkit2gtk-4\.1\.so\.0' && return 0
    for d in /usr/lib /usr/lib64 /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu; do
        [ -e "$d/libwebkit2gtk-4.1.so.0" ] && return 0
    done
    return 1
}

if ! tem_webkit; then
    if command -v pacman >/dev/null; then cmd="sudo pacman -S --needed --noconfirm webkit2gtk-4.1"
    elif command -v apt-get >/dev/null; then cmd="sudo apt-get install -y libwebkit2gtk-4.1-0"
    elif command -v dnf >/dev/null; then cmd="sudo dnf install -y webkit2gtk4.1"
    elif command -v zypper >/dev/null; then cmd="sudo zypper install -y libwebkit2gtk-4_1-0"
    else cmd=""; fi
    aviso "Falta o WebKitGTK 4.1, que desenha a janela do Selo."
    # o binário é ligado ao WebKitGTK: sem ele não abre nem o `selo painel`
    if [ -n "$cmd" ] && pergunta "Instalar agora com \`$cmd\`?" s; then
        $cmd </dev/null || erro "não consegui instalar o WebKitGTK; instale e rode de novo."
    elif [ -n "$cmd" ]; then
        erro "o Selo precisa do WebKitGTK 4.1 para abrir. Instale com \`$cmd\` e rode o instalador de novo."
    else
        erro "o Selo precisa do WebKitGTK 4.1 para abrir. Instale o pacote webkit2gtk 4.1 da sua distro e rode o instalador de novo."
    fi
fi

# ---------- o binário ----------
mkdir -p "$BIN"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [ "$MODO" = compilar ]; then
    [ -f Cargo.toml ] && grep -q '^name = "selo"' Cargo.toml || erro "rode --compilar de dentro da pasta do Selo."
    command -v cargo >/dev/null || erro "falta o Rust: https://rustup.rs"
    azul "Compilando (alguns minutos na primeira vez)…"
    cargo build --release --locked
    install -Dm755 target/release/selo "$BIN/selo"
    cp selo.desktop "$TMP/selo.desktop"
    cp web/marca.svg "$TMP/selo.svg"
    cp -r systemd "$TMP/systemd"
else
    case "$(uname -m)" in
        x86_64|amd64) ARQ=x86_64 ;;
        aarch64|arm64) ARQ=aarch64 ;;
        *) erro "processador $(uname -m) sem binário pronto; clone o repositório e rode: sh install.sh --compilar" ;;
    esac
    URL="https://github.com/$REPO/releases/latest/download/selo-linux-$ARQ.tar.gz"
    azul "Baixando o Selo ($ARQ)…"
    if command -v curl >/dev/null; then curl -fSL --progress-bar "$URL" -o "$TMP/selo.tar.gz"
    elif command -v wget >/dev/null; then wget -q --show-progress "$URL" -O "$TMP/selo.tar.gz"
    else erro "preciso do curl ou do wget."; fi
    tar -xzf "$TMP/selo.tar.gz" -C "$TMP"
    install -Dm755 "$TMP/selo" "$BIN/selo"
fi

# ---------- menu de apps ----------
mkdir -p "$APPS" "$ICONES"
# o menu não enxerga ~/.local/bin em toda distro: o atalho leva o caminho completo
sed "s|^Exec=selo|Exec=$BIN/selo|" "$TMP/selo.desktop" > "$APPS/selo.desktop"
install -m644 "$TMP/selo.svg" "$ICONES/selo.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" 2>/dev/null || true
azul "Selo $("$BIN/selo" --version | cut -d' ' -f2) instalado em $BIN/selo"

# ---------- Ollama e o modelo ----------
mem_gb=$(awk '/^MemTotal:/ {printf "%d", $2/1024/1024}' /proc/meminfo)
if [ "$mem_gb" -ge 14 ]; then MODELO="qwen3:8b"
elif [ "$mem_gb" -ge 7 ]; then MODELO="qwen3:4b-instruct"
else MODELO="qwen3:1.7b"; fi

if ! command -v ollama >/dev/null; then
    aviso "O Selo usa o Ollama para rodar a IA neste computador."
    if pergunta "Instalar o Ollama agora (script oficial de ollama.com, pede sudo)?" s; then
        curl -fsSL https://ollama.com/install.sh | sh
    fi
fi

if command -v ollama >/dev/null; then
    if ! curl -fs http://localhost:11434/api/tags >/dev/null 2>&1; then
        (ollama serve >/dev/null 2>&1 &)
        sleep 3
    fi
    if ollama list 2>/dev/null | awk 'NR>1 {print $1}' | grep -qx "$MODELO"; then
        azul "Modelo $MODELO já está aqui."
    elif pergunta "Baixar o modelo $MODELO (${mem_gb} GB de RAM; uns 1,5 a 5 GB de download)?" s; then
        ollama pull "$MODELO"
    else
        aviso "Depois, rode: ollama pull $MODELO"
    fi
else
    aviso "Sem o Ollama a triagem não roda (o correio funciona). Instale em https://ollama.com e rode: ollama pull $MODELO"
fi

# ---------- rotina diária ----------
if command -v systemctl >/dev/null && pergunta "Separar o email sozinho todo dia às 7h?" n; then
    mkdir -p "$SYSTEMD"
    sed "s|^ExecStart=.*|ExecStart=$BIN/selo diario|" "$TMP/systemd/selo.service" > "$SYSTEMD/selo.service"
    cp "$TMP/systemd/selo.timer" "$SYSTEMD/selo.timer"
    mkdir -p "$HOME/.local/share/selo"
    systemctl --user daemon-reload
    systemctl --user enable --now selo.timer
fi

case ":$PATH:" in
    *":$BIN:"*) ;;
    *) aviso "Aviso: $BIN não está no seu PATH. O atalho do menu funciona; no terminal use $BIN/selo." ;;
esac

echo
azul "Pronto. Abra o Selo pelo menu de apps (ou \`selo app\`)."
echo "Na primeira vez ele pede o seu Gmail e uma senha de app."
echo "Ele começa em modo simulação: mostra o que faria sem mexer no seu email."
