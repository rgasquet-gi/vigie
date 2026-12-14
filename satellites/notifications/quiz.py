# SPDX-License-Identifier: Apache-2.0
"""Micro-quiz hebdomadaire publié dans Teams, Slack ou Google Chat.

Une question courte part dans le canal de l'espace, au jour et à l'heure
choisis. Chacun répond dans Vigie (page du satellite, derrière la connexion) :
la réponse n'est enregistrée qu'après validation explicite, jamais sur un
simple clic, car les outils de discussion ouvrent parfois les liens d'eux-mêmes
pour en afficher l'aperçu. Les réponses restent anonymes : l'administrateur ne
voit que la participation et le taux de bonnes réponses.
"""

QUESTIONS = [
    {
        "q": "Un message de votre banque vous demande de confirmer vos identifiants « sous 24 heures ». Que faites-vous ?",
        "options": ["Je clique sur le lien pour vérifier", "Je réponds au message pour demander des précisions",
                    "Je passe par l'application ou le site habituel de ma banque", "Je transfère le message à un collègue"],
        "answer": 2,
        "why": "L'urgence est un levier classique. Passez toujours par un canal que vous connaissez déjà, jamais par le lien reçu.",
    },
    {
        "q": "Quel mot de passe est le plus solide ?",
        "options": ["P@ssw0rd2024!", "Chat-Velo-Orage-Lundi", "Marie1985", "azerty123456"],
        "answer": 1,
        "why": "Une phrase de passe de plusieurs mots est longue, donc difficile à deviner, et facile à retenir.",
    },
    {
        "q": "Vous recevez une demande de validation de connexion que vous n'avez pas lancée. Que faites-vous ?",
        "options": ["J'accepte, c'est sûrement un bug", "Je refuse et je préviens l'équipe sécurité",
                    "J'attends qu'elle disparaisse", "J'accepte puis je change mon mot de passe"],
        "answer": 1,
        "why": "Quelqu'un connaît probablement votre mot de passe. Refuser bloque l'accès ; prévenir permet de réagir vite.",
    },
    {
        "q": "Un fournisseur annonce par e-mail un changement de coordonnées bancaires. Quelle est la bonne réaction ?",
        "options": ["Mettre à jour le fichier fournisseurs", "Répondre à l'e-mail pour confirmer",
                    "Appeler le fournisseur au numéro déjà connu", "Attendre la prochaine facture"],
        "answer": 2,
        "why": "C'est le scénario de la fraude au virement. On vérifie toujours par téléphone, au numéro habituel.",
    },
    {
        "q": "Vous trouvez une clé USB sur le parking. Que faites-vous ?",
        "options": ["Je la branche pour trouver son propriétaire", "Je la remets au service informatique",
                    "Je la garde, elle peut servir", "Je la branche sur un ordinateur personnel"],
        "answer": 1,
        "why": "Une clé abandonnée peut contenir un programme malveillant qui s'exécute dès le branchement.",
    },
    {
        "q": "Comment vérifier où mène un lien avant de cliquer ?",
        "options": ["En lisant le texte du lien", "En survolant le lien pour afficher l'adresse réelle",
                    "En regardant le logo du message", "C'est impossible"],
        "answer": 1,
        "why": "Le texte affiché peut mentir ; l'adresse qui apparaît au survol est celle qui sera réellement ouverte.",
    },
    {
        "q": "Vous avez cliqué sur un lien douteux. Quelle est la meilleure attitude ?",
        "options": ["Ne rien dire, ce n'est sûrement rien", "Éteindre l'ordinateur et partir",
                    "Prévenir tout de suite l'équipe sécurité", "Supprimer le message pour effacer les traces"],
        "answer": 2,
        "why": "Prévenir vite limite les dégâts. C'est le bon réflexe, pas une faute.",
    },
    {
        "q": "Une affiche propose un QR code pour « régulariser une amende de stationnement ». Que faire ?",
        "options": ["Scanner et payer pour éviter une majoration", "Vérifier l'adresse affichée et passer par le site officiel",
                    "Scanner puis saisir sa carte si le site a l'air sérieux", "Partager l'affiche à ses collègues"],
        "answer": 1,
        "why": "Les faux QR codes collés sur des affiches mènent souvent vers des sites de paiement frauduleux.",
    },
    {
        "q": "Le support informatique vous appelle et vous demande votre mot de passe pour « une maintenance ». Vous :",
        "options": ["Le donnez, c'est le support", "Le donnez puis le changez juste après",
                    "Refusez : personne n'a besoin de votre mot de passe", "L'envoyez plutôt par e-mail"],
        "answer": 2,
        "why": "Aucun service légitime ne demande votre mot de passe. C'est une technique d'ingénierie sociale.",
    },
    {
        "q": "Pourquoi activer la double authentification ?",
        "options": ["Pour ne plus avoir de mot de passe", "Pour qu'un mot de passe volé ne suffise pas à entrer",
                    "Pour accélérer la connexion", "Pour partager son compte en sécurité"],
        "answer": 1,
        "why": "Le second facteur bloque l'accès même si le mot de passe a fuité.",
    },
    {
        "q": "Un collègue vous demande en urgence, par message, d'acheter des cartes cadeaux pour un client. Que faites-vous ?",
        "options": ["J'achète, c'est urgent", "Je vérifie de vive voix ou par un autre canal",
                    "J'envoie les codes par message", "Je demande à un autre collègue de le faire"],
        "answer": 1,
        "why": "Urgence, demande inhabituelle, paiement difficile à tracer : trois signaux d'arnaque réunis.",
    },
    {
        "q": "Que faire d'un message suspect reçu dans votre boîte ?",
        "options": ["Le supprimer sans rien dire", "Le signaler avec le bouton « Signaler »",
                    "Répondre pour démasquer l'expéditeur", "Le transférer à toute l'équipe pour prévenir"],
        "answer": 1,
        "why": "Le signalement permet à l'équipe sécurité de protéger tout le monde, par exemple en bloquant l'expéditeur.",
    },
]

DAYS = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"]
