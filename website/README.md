# Logicraft GitHub Pages

The overview, labs, and reference index are authored here as HTML fragments.
`build.py` wraps them in the shared layout and copies the workbench captures
from the version tag at the local public `release` ref. Use Python 3.10 or later.

```sh
python3 website/build.py /tmp/logicraft-pages
python3 -m http.server 8000 --directory /tmp/logicraft-pages
```

Open http://localhost:8000/. The labs use workbench screenshots and measured data from the public release.
The desktop instructions and reference links target that release.
Pass `--screenshot-ref v0.1.0-alpha.5` to build against a specific release tag.

The public repository serves the root of `gh-pages` through GitHub Pages.
To update it, check out that branch in a separate directory, build into that
directory, review the diff, and push the generated files to `gh-pages`.
The build output uses relative asset and page URLs so it works below
`/logicraft/`. If a generated page or asset is removed from the build,
remove its old file from the publishing branch as part of the same update.

The downloadable circuits and raw measurements are in `evidence/`, alongside
the [measurement provenance](evidence/README.txt).
