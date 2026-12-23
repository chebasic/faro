# Créditos

Faro es un proyecto no oficial, sin relación con Blizzard Entertainment.

La forma de entregar la sesión al juego (clave del registro, nombres de los
valores, entropía de DPAPI y argumentos de arranque) sigue lo documentado por:

- [Waypoint](https://github.com/wowlocal/waypoint-launcher), licencia 0BSD.
- [Scuffle](https://github.com/nyrda/scuffle), licencia MIT.

El formato del almacén del juego y la forma de instalarlo siguen también a esos
dos proyectos, y a la documentación de [wowdev.wiki](https://wowdev.wiki/TACT).

## Interfaz

`faro-ui` usa [Slint](https://slint.dev), © SixtyFPS GmbH, bajo la
[Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md).
Esa licencia pide atribución: el distintivo de Slint está en la pantalla
«Acerca de», accesible desde la pantalla de inicio. No la cubre la licencia MIT
de Faro, y no permite usar Slint en sistemas empotrados.

También usa, entre otras, [gilrs](https://gitlab.com/gilrs-project/gilrs),
[image](https://github.com/image-rs/image) y
[chrono](https://github.com/chronotope/chrono), con licencias MIT o Apache 2.0.

El arte que dibuja Faro (paisajes, faro y logotipo) es propio y se genera en el
código; no incluye imágenes de terceros.
