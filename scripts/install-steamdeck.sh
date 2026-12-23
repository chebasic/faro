#!/bin/sh
# Instala la interfaz de Faro para tu usuario. Se ejecuta en Modo Escritorio,
# no usa sudo y se puede repetir.
#
#   ./install-steamdeck.sh              instala o actualiza
#   ./install-steamdeck.sh --demo       igual, pero abre la demostración
#   ./install-steamdeck.sh --uninstall  quita Faro; los juegos no se tocan
set -eu

data="${XDG_DATA_HOME:-$HOME/.local/share}"
app="$data/faro/app"
entry="$data/applications/faro.desktop"
demo=""

case "${1:-}" in
"") ;;
--demo) demo=" --demo" ;;
--uninstall)
    # Solo lo que puso este script. Juegos, sesión y ajustes se quedan.
    rm -rf "$app"
    rm -f "$entry"
    echo "Faro se ha desinstalado. Tus juegos siguen donde estaban."
    echo "Si lo añadiste a Steam, quítalo también desde la biblioteca."
    exit 0
    ;;
*)
    echo "Uso: $0 [--demo | --uninstall]" >&2
    exit 2
    ;;
esac

here=$(cd "$(dirname "$0")" && pwd)
if [ "$here" = "$app" ]; then
    echo "Para actualizar, usa el install-steamdeck.sh de la descarga nueva." >&2
    exit 1
fi
from="$here"
# Desde una copia del código fuente.
[ -f "$from/faro-ui" ] || from="$here/../target/x86_64-unknown-linux-gnu/release"
if [ ! -f "$from/faro-ui" ]; then
    echo "No encuentro faro-ui junto a este script." >&2
    exit 1
fi

mkdir -p "$app" "$data/applications"
# Copiar y renombrar permite actualizar aunque Faro esté abierto.
cp "$from/faro-ui" "$app/faro-ui.new"
chmod 755 "$app/faro-ui.new"
mv -f "$app/faro-ui.new" "$app/faro-ui"
for file in LICENSE NOTICE.md; do
    if [ -f "$here/$file" ]; then
        cp "$here/$file" "$app/"
    elif [ -f "$here/../$file" ]; then
        cp "$here/../$file" "$app/"
    fi
done
cp "$here/$(basename "$0")" "$app/install-steamdeck.sh.new"
mv -f "$app/install-steamdeck.sh.new" "$app/install-steamdeck.sh"
"$app/faro-ui" --export-art "$app/art"

cat >"$entry" <<END
[Desktop Entry]
Type=Application
Name=Faro
Comment=Instalar y jugar a WoW: Forever
Exec="$app/faro-ui"$demo
Icon=$app/art/icono.png
Terminal=false
Categories=Game;
END

cat <<END

Faro está instalado en $app
y aparece en el menú de aplicaciones.

Para usarlo en Modo Juego:

  1. Abre Steam en Modo Escritorio.
  2. «Juegos» > «Añadir un juego que no es de Steam a mi biblioteca».
  3. Marca «Faro» y pulsa «Añadir los programas seleccionados».
  4. Para ponerle imágenes, abre su página en la biblioteca y usa el botón
     derecho. En el selector de archivos, Ctrl+H muestra las carpetas ocultas.
     Están en $app/art:
       portada.png    la carátula vertical de la biblioteca
       cabecera.png   la carátula apaisada de «Recientes»
       fondo.png      el fondo de su página
       logo.png       el logotipo sobre el fondo
       icono.png      el icono, en «Propiedades»
  5. Si el mando no responde, en los controles de Faro elige la plantilla
     «Mando».

Para quitarlo: $app/install-steamdeck.sh --uninstall
END
