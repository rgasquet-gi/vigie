# Présentation

Vigie est une plateforme open source de sensibilisation à la cybersécurité. Elle sert à former les collaborateurs d'une organisation aux bons réflexes et à mesurer leur vigilance au fil du temps.

Elle est conçue pour être **opérée sous votre propre marque** : un intégrateur, une ESN, un MSP ou un RSSI externalisé peut la proposer à ses clients, chacun dans son espace, avec son nom, son logo, ses couleurs et son domaine.

## Ce que fait Vigie

| Module | Pour qui | Ce qu'il apporte |
|---|---|---|
| Formation | Tous les collaborateurs | 9 modules courts avec animations, exercices interactifs, quiz corrigés et expliqués |
| Progression | Tous les collaborateurs | Points, grades, badges et défi anonyme entre services, sans aucune pénalité |
| Simulations de phishing | Administrateurs | Campagnes ciblées par service, suivi des ouvertures, clics et signalements, page pédagogique immédiate |
| Boîte à outils | Tous les collaborateurs | Guides, procédures, ressources officielles, testeur de mot de passe et analyseur de lien |
| Tableau de bord | Responsables et administrateurs | Indicateurs et score de risque par service, export CSV |

## Principes

- **Libre** : licence Apache 2.0. Vous pouvez l'utiliser, la modifier et la revendre, y compris dans une offre commerciale.
- **Sobre à exploiter** : un binaire Rust et une base PostgreSQL. Il tourne sous Docker, Kubernetes, k3s, RKE2 et OpenShift.
- **Sûre par défaut** : double authentification obligatoire pour les rôles privilégiés, sessions protégées, image non root.
- **Formatrice, jamais piégeuse** : les simulations ciblent uniquement les collaborateurs de l'espace et ne collectent aucune saisie. Voir [Simulations de phishing](utiliser/phishing.md).

## Par où commencer

- Pour essayer en cinq minutes : [Essai rapide avec Docker](demarrer/docker.md).
- Pour un cluster : [Installation sur Kubernetes](demarrer/kubernetes.md).
- Pour configurer un premier espace : [Premiers pas de l'administrateur](utiliser/premiers-pas.md).

## État du projet

Vigie est en version 0.x. Les fonctionnalités ci-dessus sont disponibles ; l'authentification unique OpenID Connect et le provisionnement SCIM 2.0 sont disponibles , ainsi que SAML 2.0 par un satellite. La [feuille de route](https://github.com/rgasquet-gi/vigie/blob/main/ROADMAP.md) donne le détail.
