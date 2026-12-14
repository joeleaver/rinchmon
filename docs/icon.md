# Icon

rinchmon's logo is a tongue of fire, in the colours its gauges turn when
warm and hot. Its app id is `io.github.joeleaver.rinchmon`, and its icons
are laid out as the freedesktop `hicolor` theme, under
[`assets/icons/hicolor`](../assets/icons/hicolor):

- `scalable/apps/io.github.joeleaver.rinchmon.svg`: the logo, in colour.
- `symbolic/apps/io.github.joeleaver.rinchmon-symbolic.svg`: its
  one-colour silhouette, for panels and themes that draw icons in the text
  colour.

The window carries the logo as its icon, rendered from the SVG at build
time. On Wayland a compositor finds a window's icon through the desktop
entry named after its app id. Until rinchmon is installed with a
system-wide entry, rinch writes a copy of the icon to
`$XDG_DATA_HOME/rinch/icons` and a hidden entry naming it to
`$XDG_DATA_HOME/applications` (`~/.local/share` by default) when the window
opens.

