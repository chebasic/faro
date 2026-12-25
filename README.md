# <img src="brand/01-icon/afk-icon.svg" width="32" alt=""> AFK

*away from Battle.net*

Launcher libre y ligero para jugar a WoW: Forever en Steam Deck sin la app de
Battle.net. El proyecto está empezando.

No es oficial ni tiene relación con Blizzard Entertainment.

| Crate | Qué hace |
|---|---|
| `crates/api` | Contrato entre la interfaz y el motor |
| `crates/engine` | Instala, actualiza y repara el juego desde los servidores de Blizzard |
| `crates/ui` | La interfaz (`afk-ui`), en Slint |
| `crates/launcher` | Sesión, arranque con Proton y manejo por terminal |
| `crates/bridge` | Programa de Windows que entrega la sesión al juego |
| `crates/ticket` | Ticket de sesión y protocolo del puente |

Para probarlo en la consola, lee [GUIA.md](GUIA.md).

## Interfaz

`afk-ui` instala, actualiza, repara y abre el juego. Para iniciar sesión abre
la página de Battle.net en Chromium, con un perfil aparte que borra al terminar,
y recoge la sesión de la dirección final. Se escribe con el teclado de Steam.
Con `--demo` usa un motor de demostración, sin red ni disco:

```bash
cargo run -p afk-ui -- --demo
```

Para ir directamente a un estado, combina estas opciones:

```bash
cargo run -p afk-ui -- --demo --state working --games 6
cargo run -p afk-ui -- --demo --account expired --open account
cargo run -p afk-ui -- --demo --state ready --screenshot inicio.png --size 1920x1080
cargo run -p afk-ui -- --demo --open welcome
cargo run -p afk-ui -- --demo --open catalog
cargo run -p afk-ui -- --demo --splash 1700 --screenshot splash.png
```

`--help` las lista todas. En Linux va a pantalla completa (`--windowed` lo
evita). Para compilar allí hacen falta `pkg-config`, `libfontconfig1-dev` y
`libudev-dev`.

| Acción | Mando | Teclado |
|---|---|---|
| Moverse | Cruceta o stick izquierdo | Flechas |
| Aceptar | A | Intro o espacio |
| Volver | B | Esc o retroceso |
| Opciones del juego | Menú (☰) | M |
| Menú de AFK | Ver (⧉) | Tab |

La primera vez, AFK guía por unos pasos: comprueba la consola, conecta la cuenta
y abre el catálogo para elegir el primer juego. No salen si ya hay un juego o una
sesión.

También responde al tacto y al ratón. Mientras el juego está abierto o la
ventana no tiene el foco, no lee el mando ni se redibuja. Las animaciones se
quitan en «Ajustes», con `--reduce-motion` o con `AFK_REDUCED_MOTION=1`.

En el menú del juego, «Compatibilidad» elige con qué Proton se abre, entre los
que ya están instalados en Steam. AFK lo recuerda; en «Automático» prefiere
Proton Experimental.

El fondo también se elige en «Ajustes»: los de `brand/backgrounds/`, el
abstracto o la imagen del juego.

### Otros juegos

La estantería solo tiene tus juegos y una tarjeta «+», que abre el catálogo de
Battle.net. De momento, AFK solo instala y abre WoW: Forever; los demás salen
como no disponibles. Sus imágenes se descargan del catálogo público de Blizzard,
el mismo que usa su launcher. AFK las baja solo la primera vez que se abre, y
cada una aparece en cuanto llega. Si falta alguna, para descargarla a mano:

```sh
cargo run --release -p afk-ui -- --fetch-catalog
```

Son de Blizzard: se guardan en tu equipo y no forman parte de AFK.

### En la Steam Deck

El flujo `build` genera `afk-steamdeck`. En Modo Escritorio, descomprímelo
y ejecuta:

```bash
./install-steamdeck.sh --demo
```

Sin `--demo` quedará listo para el motor real.

### Publicar una versión

AFK busca versiones nuevas en las releases de este repositorio. Para publicar
una, cambia `version` en `Cargo.toml`, ejecuta `cargo check` para que
`Cargo.lock` la recoja, haz commit de los dos y sube una etiqueta con el mismo
número:

```bash
git tag v0.2.0 && git push origin main v0.2.0
```

El flujo `build` compila el paquete y crea la release. Una versión solo se
instala si su SHA-256 coincide con el que da GitHub y si arranca en la consola.

La interfaz usa [Slint](https://slint.dev) con su licencia gratuita para
aplicaciones de escritorio; ver [NOTICE.md](NOTICE.md).
