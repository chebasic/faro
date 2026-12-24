# Créditos

AFK es un proyecto no oficial, sin relación con Blizzard Entertainment.

La forma de entregar la sesión al juego (clave del registro, nombres de los
valores, entropía de DPAPI y argumentos de arranque) sigue lo documentado por:

- [Waypoint](https://github.com/wowlocal/waypoint-launcher), licencia 0BSD.
- [Scuffle](https://github.com/nyrda/scuffle), licencia MIT.

El formato del almacén del juego y la forma de instalarlo siguen también a esos
dos proyectos, y a la documentación de [wowdev.wiki](https://wowdev.wiki/TACT).

## Interfaz

`afk-ui` usa [Slint](https://slint.dev), © SixtyFPS GmbH, bajo la
[Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md).
Esa licencia pide atribución: el distintivo de Slint está en la pantalla
«Acerca de», accesible desde la pantalla de inicio. No la cubre la licencia MIT
de AFK, y no permite usar Slint en sistemas empotrados.

También usa, entre otras, [gilrs](https://gitlab.com/gilrs-project/gilrs),
[image](https://github.com/image-rs/image) y
[chrono](https://github.com/chronotope/chrono), con licencias MIT o Apache 2.0.

El arte de AFK (icono, logotipo, imágenes de Steam y fondos) es propio y no
incluye imágenes de terceros, salvo los fondos. El logotipo está dibujado con
[Jost](https://github.com/indestructible-type/Jost), bajo la
[SIL Open Font License 1.1](brand/Jost-OFL.txt).

Los fondos de `brand/backgrounds/` («After Hours») son adaptaciones generadas a
partir de fotografías y renders de Unsplash. Sus autores están en
[CREDITS.txt](brand/backgrounds/CREDITS.txt). Las originales se publican bajo la
[licencia de Unsplash](https://unsplash.com/license), así que la licencia MIT de
AFK no cubre los fondos.
