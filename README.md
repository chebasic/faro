# Faro

Launcher libre y ligero para jugar a WoW: Forever en Steam Deck sin la app de
Battle.net. «Faro» es un nombre provisional y el proyecto está empezando.

No es oficial ni tiene relación con Blizzard Entertainment.

| Crate | Qué hace |
|---|---|
| `crates/api` | Contrato entre la interfaz y el motor |
| `crates/engine` | Instala, actualiza y repara el juego desde los servidores de Blizzard |
| `crates/launcher` | Sesión, arranque con Proton y manejo por terminal |
| `crates/bridge` | Programa de Windows que entrega la sesión al juego |
| `crates/ticket` | Ticket de sesión y protocolo del puente |

Para probarlo en la consola, lee [GUIA.md](GUIA.md).
