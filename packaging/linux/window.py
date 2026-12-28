# The window of GridFlow on an X server, for the tests of the packages. Usage:
#
#   window.py <display> <look|close>
#
# `look` succeeds once the window is there and something is drawn in it, and prints its class; `close`
# asks it to close, as its button does.
import sys
from Xlib import X, display, error
from Xlib.protocol import event

screen = display.Display(sys.argv[1])
found = None
for window in screen.screen().root.query_tree().children:
    try:
        if window.get_wm_name() == "GridFlow" and window.get_attributes().map_state == X.IsViewable:
            found = window
    except error.XError:
        pass
if found is None:
    sys.exit("there is no window")
if sys.argv[2] == "close":
    protocols = screen.intern_atom("WM_PROTOCOLS")
    data = (32, [screen.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0])
    found.send_event(event.ClientMessage(window=found, client_type=protocols, data=data))
    screen.sync()
else:
    size = found.get_geometry()
    image = found.get_image(0, 0, size.width, size.height, X.ZPixmap, 0xFFFFFFFF).data
    colours = {image[at:at + 4] for at in range(0, len(image), 4)}
    if len(colours) < 20:
        sys.exit(f"the window has only {len(colours)} colours")
    print(found.get_wm_class()[1])
