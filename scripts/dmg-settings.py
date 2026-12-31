"""dmgbuild settings, evaluated with target/release as the working directory."""

format = "UDZO"
filesystem = "HFS+"
files = ["Drops.app"]
symlinks = {"Applications": "/Applications"}
icon = "Drops.app/Contents/Resources/Drops.icns"

# dmgbuild combines this image with installer@2x.png for Retina displays.
background = "installer.png"
window_rect = ((160, 160), (560, 308))
default_view = "icon-view"
icon_locations = {"Drops.app": (132, 155), "Applications": (428, 155)}
icon_size = 104
text_size = 13
label_pos = "bottom"
arrange_by = None
show_toolbar = False
show_sidebar = False
show_status_bar = False
show_pathbar = False
show_tab_view = False
