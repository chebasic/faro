# Faro: prueba técnica en Steam Deck

«Faro» es un nombre provisional. Esta versión debe responder a tres preguntas:

1. ¿Entra WoW: Forever con la sesión que le entrega Faro?
2. ¿Cuánto dura esa sesión antes de pedir otro inicio?
3. ¿Se puede usar el llavero del sistema, también en Modo Juego?

La interfaz instala, actualiza, repara y abre el juego, e inicia sesión.

> Las condiciones de Blizzard prohíben las herramientas de terceros no
> autorizadas. Usar Faro podría tener consecuencias para tu cuenta.

## Qué necesitas

- Proton Experimental, instalado desde Steam.
- Unos 53 GB libres, o 93 GB con las texturas HighRes.
- El paquete `faro.tar.gz`, que genera el flujo `build` de GitHub Actions
  (`faro-steamdeck`).

## Con la interfaz

En Modo Escritorio, abre Konsole en la carpeta del paquete.

1. Instala Faro. Al terminar explica cómo añadirlo a Steam:

   ```bash
   ./install-steamdeck.sh
   ```

2. Abre Faro, en Modo Juego o en Modo Escritorio, y elige «Cuenta» >
   «Iniciar sesión en Battle.net». Se abre la página oficial en Chromium (el
   instalador lo añade si falta). Toca cada campo y escribe con el teclado de
   Steam (Steam + X). La ventana se cierra sola al terminar.

3. Instala el juego y juega. Puedes cerrar Faro a media descarga: queda en
   pausa.

## Por terminal

Sirve para medir cuánto dura la sesión.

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

6. En Modo Juego, abre el juego desde Faro y comprueba que se ve, que responde
   al mando y que el mando vuelve a Faro al cerrarlo.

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
