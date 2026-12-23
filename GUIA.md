# Faro: prueba técnica en Steam Deck

«Faro» es un nombre provisional. Esta versión responde a tres preguntas antes
de construir la interfaz:

1. ¿Entra WoW: Forever con la sesión que le entrega Faro?
2. ¿Cuánto dura esa sesión antes de pedir otro inicio?
3. ¿Se puede usar el llavero del sistema, también en Modo Juego?

Todavía no instala ni actualiza el juego, y se maneja por terminal.

> Las condiciones de Blizzard prohíben las herramientas de terceros no
> autorizadas. Usar Faro podría tener consecuencias para tu cuenta.

## Qué necesitas

- Proton Experimental, instalado desde Steam.
- WoW: Forever instalado: una carpeta `World of Warcraft` que contenga
  `_forever_/Wow.exe`. Ocupa unos 51 GB sin texturas HighRes.
- `faro` y `faro-bridge.exe` juntos en la misma carpeta. Los genera el flujo
  `build` de GitHub Actions (`faro-steamdeck`).

## Pasos

En Modo Escritorio, abre Konsole en esa carpeta.

1. Comprueba la consola. No cambia nada, salvo una entrada de prueba en el
   llavero que borra enseguida:

   ```bash
   ./faro doctor
   ```

   Si no encuentra el juego, añade `--game` con su carpeta.

2. Inicia sesión. Al final pega la dirección que empieza por
   `http://localhost:0/?ST=`. Trátala como una contraseña:

   ```bash
   ./faro login --region eu
   ```

3. Juega. La primera vez tarda más porque Proton prepara su carpeta:

   ```bash
   ./faro play
   ```

   Al cerrar el juego, responde si entró sin pedirte la contraseña.

4. Repite el paso 3 al cabo de 1, 4, 9 y 24 horas, sin volver a iniciar sesión.
   Después mira el resultado:

   ```bash
   ./faro status
   ```

5. En Modo Juego, añade `faro` a Steam con `play` como opción de lanzamiento y
   comprueba que el juego se ve y responde al mando.

## Dónde guarda las cosas

Todo está en `~/.local/share/faro`:

| Qué | Dónde |
|---|---|
| Sesión | Llavero del sistema. Si no responde, `session/ticket`, legible solo por tu usuario pero **sin cifrar** |
| Carpeta de Windows | `proton/` |
| Medidas | `launches.tsv`: horas y respuestas, sin datos de tu cuenta |

Faro nunca ve tu contraseña. El ticket no aparece en argumentos ni registros,
y se borra de Wine al cerrar el juego. Si Faro se cierra a la fuerza mientras
juegas, queda ahí hasta el siguiente arranque.

`./faro logout` borra la sesión guardada.
