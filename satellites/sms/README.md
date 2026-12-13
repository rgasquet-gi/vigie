# Satellite « Simulations SMS »

Module satellite de référence de Vigie : campagnes de SMS piégés (smishing), page d'explication aux couleurs de l'espace et formation juste à temps. Il suit le [contrat des modules satellites](../../docs/src/utiliser/satellites.md) et n'utilise que la bibliothèque standard de Python.

Documentation d'utilisation : [Simulations par SMS](../../docs/src/utiliser/sms.md).

```bash
docker run -e VIGIE_URL=http://vigie:8080 -e VIGIE_EXTENSION_SECRET=… -v sms:/data ghcr.io/rgasquet-gi/vigie-sms
```
