# Hippo in-game mod

Hippo's version of [PolyPlus](https://github.com/Polyfrost/PolyPlus) (GPL-3.0-only), the OneClient
companion mod that draws the in-game menus. `hippo.patch` holds every change against upstream
commit `a7fcac98f622f932a815e73651a30d1de4d9844d`; `.github/workflows/mod.yml` builds it for 1.21.11.

`oneconfig.patch` does the same for [OneConfig](https://github.com/Polyfrost/OneConfig) (LGPL-3.0 with
Polyfrost's additional terms) against commit `a12eb309ea6708699b2fd1d015402f65ef410022`: HUD text gets a
shadow by default, the shadow is much darker, and HUD backgrounds are square rather than rounded. Each of
those stays a per-HUD setting, so they can be changed back in game.
