# AFK — guión del splash: «La luz de la tienda»

**Idea.** El icono es una tienda de campaña en la noche, y la tienda es del mismo
color que la noche. Así que al principio está ahí, pero no se ve: hace falta que
alguien encienda la luz. Al final entramos por la puerta, y dentro está la interfaz.

**Duración.** 2,6 s, más lo que tarde en cargar. Sin sonido. Colores y trazados, los de la identidad: noche
#17151F, ámbar #F2B84B y crema #F4EFE4; composición del logo apilado.

| Tiempo (ms) | Plano | Qué se ve |
| --- | --- | --- |
| 0 – 150 | Noche | Pantalla noche, vacía. |
| 150 – 650 | Se enciende la luz | En el centro crece desde el suelo un semicírculo ámbar: la puerta. Un resplandor tenue la rodea. |
| 550 – 1050 | La luz descubre la tienda | El ámbar se extiende en círculo desde la puerta hasta llenar el icono. La tienda aparece a contraluz. |
| 950 – 1400 | El nombre | El icono sube a su sitio y debajo aparece «AFK». |
| 1150 – 1500 | El lema | Aparece «away from Battle.net». |
| 1500 – 1900 | Pausa | El logo completo, quieto. Aquí espera a lo que falte por cargar; si tarda, sale una barra debajo. |
| 1900 – 2600 | Entramos | Se va el texto, la luz de la puerta se vuelve transparente y deja ver la interfaz. La cámara avanza hasta cruzar la puerta. |

## Reglas

- **Espera lo justo.** En la pausa se abren las imágenes y, la primera vez, se
  descargan las carátulas. A la red le da 5 s; a todo lo demás, 10 s. Lo que
  falte entonces aparece después, ya dentro.
- **Se puede apurar.** Cualquier botón, tecla o toque lo pasa al triple de
  velocidad y deja de esperar a la red; esa pulsación no llega a la interfaz. Desde que empieza «Entramos»,
  la interfaz ya responde.
- **No deslumbra.** El ámbar nunca llena la pantalla: al cruzar la puerta, lo que
  la rodea es la tienda, de color noche.
- **Sin animaciones, sin splash.** Con «Reducir animaciones» se abre la interfaz
  directamente.
- **Solo al abrir AFK.** No se repite al volver del juego ni del navegador.

La implementación está en `crates/ui/ui/splash.slint`. Para ver un instante:
`cargo run -p afk-ui -- --demo --splash 1700 --screenshot splash.png`.
