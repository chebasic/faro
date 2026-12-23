# Faro

Launcher libre y ligero para jugar a WoW: Forever en Steam Deck sin la app de
Battle.net. «Faro» es un nombre provisional y el proyecto está empezando.

No es oficial ni tiene relación con Blizzard Entertainment.

| Crate | Qué hace |
|---|---|
| `crates/api` | Contrato entre la interfaz y el motor |
| `crates/engine` | Instala, actualiza y repara el juego desde los servidores de Blizzard |
| `crates/ui` | La interfaz (`faro-ui`), en Slint |
| `crates/launcher` | Sesión, arranque con Proton y manejo por terminal |
| `crates/bridge` | Programa de Windows que entrega la sesión al juego |
| `crates/ticket` | Ticket de sesión y protocolo del puente |

Para probarlo en la consola, lee [GUIA.md](GUIA.md).

## Interfaz

`faro-ui` instala, actualiza, repara y abre el juego. Para iniciar sesión abre
la página de Battle.net en Chromium, con un perfil aparte que borra al terminar,
y recoge la sesión de la dirección final. Se escribe con el teclado de Steam.
Con `--demo` usa un motor de demostración, sin red ni disco:

```bash
cargo run -p faro-ui -- --demo
```

Para ir directamente a un estado, combina estas opciones:

```bash
cargo run -p faro-ui -- --demo --state working --games 6
cargo run -p faro-ui -- --demo --account expired --open account
cargo run -p faro-ui -- --demo --state ready --screenshot inicio.png --size 1920x1080
```

`--help` las lista todas. En Linux va a pantalla completa (`--windowed` lo
evita). Para compilar allí hacen falta `pkg-config`, `libfontconfig1-dev` y
`libudev-dev`.

| Acción | Mando | Teclado |
|---|---|---|
| Moverse | Cruceta o stick izquierdo | Flechas |
| Aceptar | A | Intro o espacio |
| Volver | B | Esc o retroceso |
| Opciones | Menú (☰) | Tab o M |

También responde al tacto y al ratón. Mientras el juego está abierto o la
ventana no tiene el foco, no lee el mando ni se redibuja. Las animaciones se
quitan en «Ajustes», con `--reduce-motion` o con `FARO_REDUCED_MOTION=1`.

### En la Steam Deck

El flujo `build` genera `faro-ui-steamdeck`. En Modo Escritorio, descomprímelo
y ejecuta:

```bash
./install-steamdeck.sh --demo
```

Sin `--demo` quedará listo para el motor real.

La interfaz usa [Slint](https://slint.dev) con su licencia gratuita para
aplicaciones de escritorio; ver [NOTICE.md](NOTICE.md).
