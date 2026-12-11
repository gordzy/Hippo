# Hippo in-game mod

Hippo's version of [PolyPlus](https://github.com/Polyfrost/PolyPlus) (GPL-3.0-only), the OneClient
companion mod that draws the in-game menus. `hippo.patch` holds every change against upstream
commit `a7fcac98f622f932a815e73651a30d1de4d9844d`; `.github/workflows/mod.yml` builds it for 1.21.11.

HUD looks (dark text shadow, square backgrounds) are set from this mod at runtime, once per HUD, so
they stay changeable in each HUD's own settings. OneConfig itself is not rebuilt: its build needs a
maven server that refuses anonymous downloads.
