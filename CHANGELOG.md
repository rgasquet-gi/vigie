# Changelog

## [0.5.1](https://github.com/rgasquet-gi/vigie/compare/v0.5.0...v0.5.1) (2026-12-15)


### Corrections

* **securite:** corriger les constats de la troisième passe d'audit ([5919507](https://github.com/rgasquet-gi/vigie/commit/5919507ee676c25ab31d651c803fbf4c2e2b4bad))

## [0.5.0](https://github.com/rgasquet-gi/vigie/compare/v0.4.0...v0.5.0) (2026-12-14)


### Fonctionnalités

* **crypto:** corps de la file d'envoi pris en compte par la rotation des clés ([e7f928c](https://github.com/rgasquet-gi/vigie/commit/e7f928c3dd8d002eb3a2dd736bb04926cdded91c))
* **i18n:** authentification unique, messagerie et données personnelles traduites ([0d74698](https://github.com/rgasquet-gi/vigie/commit/0d746984270f313e5627b2cf1399a5900b270c88))
* **i18n:** catalogue fourni traduit en anglais, espagnol et allemand ([87544be](https://github.com/rgasquet-gi/vigie/commit/87544beb6e4a0f53384f69b14596f1f5b0360cac))
* **i18n:** contenus, médias et éditeurs de modules et de modèles traduits ([d13db5b](https://github.com/rgasquet-gi/vigie/commit/d13db5bd9cc7917e2e16b239c030ad911dcf0ddd))
* **i18n:** espaces clients, création d'espace et messages de compte traduits ([de00303](https://github.com/rgasquet-gi/vigie/commit/de0030399fb427e4e5929f5c1a4de70d71e19a43))
* **i18n:** parcours, saisons, certificat PDF et intégrations traduits ([f2907d8](https://github.com/rgasquet-gi/vigie/commit/f2907d8ec962660341ce5609dc892c7792489508))
* **i18n:** personnalisation, modules et domaines traduits ([c124834](https://github.com/rgasquet-gi/vigie/commit/c124834d1847d69d5c9e490a58849d1c603ebc03))
* **i18n:** tableau de bord, simulations, affiches QR, signalements et utilisateurs traduits ([ea2a7a5](https://github.com/rgasquet-gi/vigie/commit/ea2a7a5b65900f84d763e982e51798b0647f237b))
* **mail:** file d'envoi avec nouvelles tentatives ([c6884bb](https://github.com/rgasquet-gi/vigie/commit/c6884bb7b7d40b0ab6385fb6cb6322b4fbff3c99))
* **notifications:** Google Chat, pour les notifications comme pour le micro-quiz ([1b7fc89](https://github.com/rgasquet-gi/vigie/commit/1b7fc890b893abc9754e50f2fb8717a5ae292f0f))
* **revendeurs:** comptage des licences par module et export CSV ([1841d36](https://github.com/rgasquet-gi/vigie/commit/1841d363856077a98468d68c43c95fcc44f18648))

## [0.4.0](https://github.com/rgasquet-gi/vigie/compare/v0.3.0...v0.4.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* **satellites:** l'en-tête devient Authorization: Extension <slug>:<horodatage>:<nonce>:<HMAC(<slug>:<espace>:<horodatage>:<nonce>)>. Les satellites du dépôt sont à jour ; un satellite tiers doit ajouter le nonce.

### Fonctionnalités

* bouton « Signaler » pour Outlook et Gmail et délai moyen de signalement ([d96c991](https://github.com/rgasquet-gi/vigie/commit/d96c991c0b4d46f5091e94d5ceab4aba13cb5874))
* chiffrement au repos des secrets avec rotation de clé ([b5176a1](https://github.com/rgasquet-gi/vigie/commit/b5176a1e0b053674e83e552367b66123ae88ea35))
* codes de secours, QR code d'enrôlement et réinitialisation de la double authentification ([41ed534](https://github.com/rgasquet-gi/vigie/commit/41ed53493fe178994e9cefca8a0feae2359819de))
* données personnelles (RGPD) : conservation, effacement et export ([a243871](https://github.com/rgasquet-gi/vigie/commit/a243871528a05d016595e2128cd62a9150926a56))
* groupes SCIM avec rôle et service associés ([5e3faee](https://github.com/rgasquet-gi/vigie/commit/5e3faee2703d94221796cbdec9db35158c8224e2))
* **i18n:** espace des collaborateurs en anglais, espagnol et allemand ([4cd5499](https://github.com/rgasquet-gi/vigie/commit/4cd5499a5145148beb63015728a9106c2ec86ca5))
* **i18n:** formation, exercices, boîte à outils, MFA, passkeys et pages d'erreur traduits ([f0e8536](https://github.com/rgasquet-gi/vigie/commit/f0e85361b35d55dc87200e27254bf167eda91f88))
* métriques Prometheus, journaux JSON et guide de sauvegarde ([4803ba5](https://github.com/rgasquet-gi/vigie/commit/4803ba5b102146739919e9f9d197f72f6d6ad08c))
* **notifications:** micro-quiz hebdomadaire dans Teams et Slack ([2913fc4](https://github.com/rgasquet-gi/vigie/commit/2913fc4b3786bd8f03da368e537b045790db82ea))
* passkeys (WebAuthn) comme second facteur ([c4fdae6](https://github.com/rgasquet-gi/vigie/commit/c4fdae64625446d282b67461e8fc03f724fa3ebe))
* relais SMTP et expéditeur propres à chaque espace ([1c5211b](https://github.com/rgasquet-gi/vigie/commit/1c5211b237cab17459e4611d5e50b0d1ff07bb47))
* revendeurs : vue d'ensemble, sièges, repère anonyme et bibliothèque partagée ([5d8438d](https://github.com/rgasquet-gi/vigie/commit/5d8438d13bdb7e4df64f87f39e68fc5b21aaf0ed))
* satellite « Modules SCORM » et formations externes ([f0bb567](https://github.com/rgasquet-gi/vigie/commit/f0bb5673a6ef2fde74e0fd5a7e8f2cb70693af31))
* satellite « Notifications Teams et Slack » et événement report.suspicious ([f9f6dcd](https://github.com/rgasquet-gi/vigie/commit/f9f6dcdc9f223b30755c6da369082852c9b8f3b2))
* satellite « Synchronisation LDAP » (pont LDAP → SCIM) ([125d812](https://github.com/rgasquet-gi/vigie/commit/125d812e92e3058ff8d32fbddd4851ff93bdc529))
* **satellites:** nonce à usage unique dans la signature Extension ([41f2b7a](https://github.com/rgasquet-gi/vigie/commit/41f2b7a22c89903dcd70a6b51521fecd4d22de2e))
* **sso:** connexion SAML 2.0 par un satellite et pont de connexion signé ([692fdfe](https://github.com/rgasquet-gi/vigie/commit/692fdfedf8c8374a3a37b6f6049c3ab8bf053ddb))
* traces OpenTelemetry (OTLP/HTTP) ([aa2405c](https://github.com/rgasquet-gi/vigie/commit/aa2405cc9dd03edcc69fe50b8d7729ae3e4b07e4))


### Corrections

* **deps:** p256 0.14 (crypto-bigint 0.7.12, RUSTSEC-2026-0387) ([78ec39e](https://github.com/rgasquet-gi/vigie/commit/78ec39e744f87b6d92d7df1c01fc45148e0c33d0))
* **docker:** copier les catalogues de traduction dans l'étape de compilation ([8c7f3f7](https://github.com/rgasquet-gi/vigie/commit/8c7f3f70233c4aacf2a104ec50dd60dfbc7b6662))
* **satellites:** double authentification exigée des responsables et administrateurs ([677e7ff](https://github.com/rgasquet-gi/vigie/commit/677e7ff7f7e95be9bd33f5cae43652cbe6995ace))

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
