// Probe actual X11 pointer alpha, which normal window screenshots omit.
#include <X11/Xlib.h>
#include <X11/extensions/Xfixes.h>
#include <stdio.h>

int main(void) {
    Display *display = XOpenDisplay(NULL);
    if (!display) return 1;
    XFixesCursorImage *image = XFixesGetCursorImage(display);
    if (!image) return 1;
    unsigned long alpha = 0;
    for (size_t i = 0; i < (size_t)image->width * image->height; ++i)
        alpha |= image->pixels[i] & 0xff000000UL;
    puts(alpha ? "visible" : "hidden");
    XFree(image);
    XCloseDisplay(display);
    return 0;
}
