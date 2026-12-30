# Archaic for seVer

Archaic is a small web browser that uses WRP (Web Rendering Proxy) on the
host. WRP does HTTPS, JavaScript, CSS and page layout, then sends each page
as a picture and HTML form. Archaic shows the picture and form, decodes the
pictures and sends clicks, keys and form data back.

## Files

- `main.c`, `page.c`, `page.h`, `html.c`, `http.c`, `gif.c`, `pic.c`,
  `archaic.h`, `candle.h`, `font6x13.h`: the portable Archaic core, copied
  from upstream Archaic (see `LICENSE`).
- `g_sver.c`: the seVer display adapter. One resizable window, draw lists,
  6x13 text as mask blits, pictures split into strips, and screen mode
  colors (16-tone gray or RGB32).
- `n_sver.c`: the seVer network adapter over the host TCP bridge. Plain TCP
  only; WRP must run on the host.
- `sver_libc.c`, `sver_compat.c`, `include/`: the small C library shim and
  the self-update stub.
- `archaic_crt0.S`: startup with `main(1, argv)`.

## Differences from upstream

- Self-update (`update.c`) is not built. seVer apps cannot replace their own
  ELF image while they run.
- `main.c` starts with automatic updates off. The `-u` option returns a
  message that updates are not available.
- No `select()` or file descriptor: `g_fd()` returns -1 and the network
  adapter polls with a short wait.
- The WRP address is kept in memory for the run. The default is
  `http://127.0.0.1:8080/`; type another address in the address box.
- The draw engine has no invert op, so an inverted rectangle is drawn as a
  black fill.

## Build and run

```sh
make -C programs/c/archaic
# install dist/apps/archaic into a volume, then run archaic under seVer
```

The manifest asks for the `network` capability, so the host shows an
Allow/Deny prompt on the first connection. The window starts at 632x320.
