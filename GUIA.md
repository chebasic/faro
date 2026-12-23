# Faro: prueba técnica en Steam Deck

«Faro» es un nombre provisional. Esta versión responde a tres preguntas antes
de construir la interfaz:

1. ¿Entra WoW: Forever con la sesión que le entrega Faro?
2. ¿Cuánto dura esa sesión antes de pedir otro inicio?
3. ¿Se puede usar el llavero del sistema, también en Modo Juego?

También instala, actualiza y repara el juego. Por ahora se maneja por terminal.

> Las condiciones de Blizzard prohíben las herramientas de terceros no
> autorizadas. Usar Faro podría tener consecuencias para tu cuenta.

## Qué necesitas

- Proton Experimental, instalado desde Steam.
- Unos 53 GB libres, o 93 GB con las texturas HighRes.
- `faro` y `faro-bridge.exe` juntos en la misma carpeta. Los genera el flujo
  `build` de GitHub Actions (`faro-steamdeck`).

## Pasos

En Modo Escritorio, abre Konsole en esa carpeta.

1. Comprueba la consola. No cambia nada, salvo una entrada de prueba en el
   llavero que borra enseguida:

   ```bash
   ./faro doctor
   ```

2. Instala el juego en `~/Games/WoW Forever`. Puedes cortar con Ctrl+C y seguir
   después con el mismo comando:

   ```bash
   ./faro install --language esES
   ```

   Para usar otra carpeta, como una de la microSD, añade `--game` con su ruta en
   este y en los demás comandos. La carpeta debe estar vacía. Con
   `--high-res si` se instalan también las texturas HighRes.

3. Inicia sesión. Al final pega la dirección que empieza por
   `http://localhost:0/?ST=`. Trátala como una contraseña:

   ```bash
   ./faro login --region eu
   ```

4. Juega. La primera vez tarda más porque Proton prepara su carpeta:

   ```bash
   ./faro play
   ```

   Al cerrar el juego, responde si entró sin pedirte la contraseña.

5. Repite el paso 4 al cabo de 1, 4, 9 y 24 horas, sin volver a iniciar sesión.
   Después mira el resultado:

   ```bash
   ./faro status
   ```

6. En Modo Juego, añade `faro` a Steam con `play` como opción de lanzamiento y
   comprueba que el juego se ve y responde al mando.

## Actualizar y reparar

```bash
./faro update
```

```bash
./faro verify
```

`verify` lee el juego entero y descarga de nuevo lo dañado. Las actualizaciones
añaden archivos y aún no borran los que dejan de usarse, así que la carpeta
crece con el tiempo.

## Dónde guarda las cosas

El juego, y en su subcarpeta `.faro` el estado de la instalación, van en la
carpeta que elijas. Lo demás está en `~/.local/share/faro`:

| Qué | Dónde |
|---|---|
| Sesión | Llavero del sistema. Si no responde, `session/ticket`, legible solo por tu usuario pero **sin cifrar** |
| Carpeta de Windows | `proton/` |
| Medidas | `launches.tsv`: horas y respuestas, sin datos de tu cuenta |

Faro nunca ve tu contraseña. El ticket no aparece en argumentos ni registros,
y se borra de Wine al cerrar el juego. Si Faro se cierra a la fuerza mientras
juegas, queda ahí hasta el siguiente arranque.

`./faro logout` borra la sesión guardada.
