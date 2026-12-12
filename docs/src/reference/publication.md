# Versions et publication

Vigie suit le [versionnage sémantique](https://semver.org/lang/fr/). Tant que la version est en 0.x, une nouvelle fonctionnalité incrémente le chiffre du milieu.

## Ce qui est publié à chaque version

| Artefact | Emplacement |
|---|---|
| Image multi-architecture (amd64, arm64) | `ghcr.io/rgasquet-gi/vigie:X.Y.Z`, `X.Y` et `latest` |
| Chart Helm | `oci://ghcr.io/rgasquet-gi/charts/vigie`, version `X.Y.Z` |
| Archive du chart | pièce jointe de la [release GitHub](https://github.com/rgasquet-gi/vigie/releases) |
| Notes de version | [CHANGELOG.md](https://github.com/rgasquet-gi/vigie/blob/main/CHANGELOG.md) et release GitHub |

La version du chart suit celle de l'application.

## Comment une version est produite

1. Chaque modification arrive sur `main` par pull request, avec des messages de commit [conventionnels](https://www.conventionalcommits.org/fr/) : `feat:` pour une fonctionnalité, `fix:` pour une correction.
2. [release-please](https://github.com/googleapis/release-please) tient à jour une PR de release qui calcule la prochaine version et rédige le changelog.
3. La fusion de cette PR crée le tag et la release GitHub. Le workflow construit alors les images nativement sur chaque architecture, les signe, puis publie et signe le chart.

## Vérifier un artefact

Voir [Vérifier l'authenticité des images](../demarrer/production.md#vérifier-lauthenticité-des-images).
