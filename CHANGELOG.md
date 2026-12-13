# Changelog

## [0.3.0](https://github.com/rgasquet-gi/vigie/compare/v0.2.0...v0.3.0) (2026-12-13)


### Fonctionnalités

* affiches QR de sensibilisation (quishing) ([620db2b](https://github.com/rgasquet-gi/vigie/commit/620db2b79e94bf8eb9bbd78d971ea8131917c3f0))
* API REST, événements, webhooks signés et export syslog ([79a3879](https://github.com/rgasquet-gi/vigie/commit/79a3879a2c21cb835b3aa68b0dd82b5471f3db25))
* campagnes planifiées, étalées et récurrentes ([efa154c](https://github.com/rgasquet-gi/vigie/commit/efa154c13f1f23394ea6436b490f332145863d16))
* certificats de fin de parcours et saisons de défis ([100acdd](https://github.com/rgasquet-gi/vigie/commit/100acdda9b0aaffd44b19f71f7996217b8fc97e3))
* modules activables par espace et offre des espaces clients ([875f82d](https://github.com/rgasquet-gi/vigie/commit/875f82da1bdd1c43b28e7417c6121c59a0fd9ed2))
* modules satellites (passerelle, identité signée, événements, API) et téléphone ([30edf88](https://github.com/rgasquet-gi/vigie/commit/30edf88b4d275fcd331393976a27da700e5c1cb5))
* parcours assignés, formation juste à temps et relances ([8348bc8](https://github.com/rgasquet-gi/vigie/commit/8348bc87c8edfa011c3db5044414efab8afacec2))
* rapport de conformité NIS 2 / ISO 27001 en PDF ([d441ea0](https://github.com/rgasquet-gi/vigie/commit/d441ea03b27f5fa83b858096867e225a50468243))
* satellite « Simulations SMS » (smishing) ([241889b](https://github.com/rgasquet-gi/vigie/commit/241889bf156ff64e53cc0ef1eb374cb8901b897f))
* **satellites:** adresse publique de l'espace transmise (X-Vigie-Base-Url) ([085aa7e](https://github.com/rgasquet-gi/vigie/commit/085aa7ec305573dad7891072ac5aaf22ab53ca0e))
* vidéos et sous-titres dans les modules ([d11ff80](https://github.com/rgasquet-gi/vigie/commit/d11ff80717dcb7eb708b0d62edac9fb8521a5952))


### Corrections

* **api:** pagination acceptée avec un filtre (limit et offset lus en texte) ([650eefe](https://github.com/rgasquet-gi/vigie/commit/650eefe4ff610362a8629bcaa53cdb87134a22fc))
* **sms:** image de base Chainguard (correctifs de sécurité à jour) ([8f3cfee](https://github.com/rgasquet-gi/vigie/commit/8f3cfee94a55ea9e55d1d918b2495b7fec19d4d5))

## [0.2.0](https://github.com/rgasquet-gi/vigie/compare/v0.1.0...v0.2.0) (2026-12-13)


### Fonctionnalités

* authentification unique OpenID Connect par espace ([02f2cef](https://github.com/rgasquet-gi/vigie/commit/02f2cef7352516f8c843b1f1f9884111e106e20c))
* éditeur de contenus (modules, quiz et modèles de simulation) ([6c1731d](https://github.com/rgasquet-gi/vigie/commit/6c1731d037b55ea2d99e1d28716bbe5e6e1e1799))
* envoi SMTP, invitations par e-mail et mot de passe oublié ([c5df7bf](https://github.com/rgasquet-gi/vigie/commit/c5df7bf60c533a0947df11033cd60fcbbf39d7f1))
* logos hébergés par Vigie et feuille de route étendue ([11c4067](https://github.com/rgasquet-gi/vigie/commit/11c4067b726f0481f5f01d983094cd1004bf42e2))
* nouvelle identité, phare en pixels et plus aucun pavillon ([c3c20a4](https://github.com/rgasquet-gi/vigie/commit/c3c20a4361bc84e59504db317372f4819b35ec20))
* provisionnement SCIM 2.0 des utilisateurs ([bf8d14f](https://github.com/rgasquet-gi/vigie/commit/bf8d14f597743d833d45a0447cb16bcd79834ed1))

## 0.1.0 (2026-12-12)


### Fonctionnalités

* **formation:** exercices interactifs, gamification et quatre nouveaux modules ([e214734](https://github.com/rgasquet-gi/vigie/commit/e21473461b97a6932ded6b43c8f10c1c3cc39168))
* **helm:** chart Kubernetes pour k8s, k3s, RKE2 et OpenShift ([4ea0a5b](https://github.com/rgasquet-gi/vigie/commit/4ea0a5b1ecc244a91e5a65107d8c5c30b817a6f2))
* plateforme Vigie v0.1 ([1c6c72e](https://github.com/rgasquet-gi/vigie/commit/1c6c72ed39693832e1309a470ab8a816dc488b75))
* **release:** publication des images OCI multi-architectures et du chart Helm ([2448ed5](https://github.com/rgasquet-gi/vigie/commit/2448ed521a06a9b0452ce0e9a30db7e03106988f))
* **ui:** nouvelle interface issue des maquettes Claude Design ([5da9eb7](https://github.com/rgasquet-gi/vigie/commit/5da9eb73f8e48013a12b34ca9c627b37d0666d80))


### Corrections

* **securite:** ajouter l'en-tête Cross-Origin-Embedder-Policy ([6bed681](https://github.com/rgasquet-gi/vigie/commit/6bed6815ed69c9b8a9e573da576b5a10e90dea1f))
* **securite:** binaire statique dans une image distroless/static ([73ceb0e](https://github.com/rgasquet-gi/vigie/commit/73ceb0eb7de067d1c2d1e88da5150001ec385c93))
* **securite:** correctifs du test d'intrusion de décembre 2026 ([da87a5e](https://github.com/rgasquet-gi/vigie/commit/da87a5e0a468858a1a99642450bb60406e86c4c8))
* **securite:** formulaires bloqués par Referrer-Policy no-referrer ([b467186](https://github.com/rgasquet-gi/vigie/commit/b4671869c60fea0a8e8266e87f41cffb26ea255a))
* **securite:** image d'exécution distroless et sonde de santé intégrée ([0548382](https://github.com/rgasquet-gi/vigie/commit/0548382a7a8621ad674a6027b73b6ca8897d3433))
* sérialiser les migrations entre réplicas avec un verrou PostgreSQL ([2c2cdb9](https://github.com/rgasquet-gi/vigie/commit/2c2cdb9542c80ca825d6a40a32d2260e7cd5bdf1))


### Documentation

* logo minimaliste à la place des pavillons sur le site ([a6ff4a6](https://github.com/rgasquet-gi/vigie/commit/a6ff4a61b747e62a1e52ab6b1f6a01eced1f1799))
* rapport d'audit de sécurité et configuration durcie ([cf0a7f6](https://github.com/rgasquet-gi/vigie/commit/cf0a7f6b8a7e3258d9bc5e83dddfb745c58687d3))
* site de présentation et documentation sur GitHub Pages ([33d01c5](https://github.com/rgasquet-gi/vigie/commit/33d01c5eb8d585eef2c042ece96f370a0edcecd4))
