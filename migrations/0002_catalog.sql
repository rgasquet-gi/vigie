-- Vigie — catalogue partagé de départ (tenant_id NULL)
-- SPDX-License-Identifier: Apache-2.0
-- Contenus originaux, réutilisables et modifiables sous licence Apache 2.0.

-- ---------------------------------------------------------------------------
-- Cours
-- ---------------------------------------------------------------------------
INSERT INTO courses (id, title, summary, content_html, duration_minutes, position) VALUES
('00000000-0000-4000-8000-000000000101',
 $$Reconnaître un e-mail de phishing$$,
 $$Les signaux qui doivent vous alerter avant de cliquer.$$,
 $body$
<p>Le phishing (ou hameçonnage) consiste à se faire passer pour un interlocuteur de confiance afin de vous pousser à cliquer, ouvrir une pièce jointe ou communiquer des informations.</p>
<h3>Les signaux d'alerte</h3>
<ul>
  <li><strong>L'urgence ou la menace</strong> : « votre compte sera suspendu dans 24 h », « dernier rappel ».</li>
  <li><strong>Un expéditeur incohérent</strong> : le nom affiché est familier, mais l'adresse réelle ne correspond pas au domaine attendu.</li>
  <li><strong>Un lien trompeur</strong> : survolez-le sans cliquer. L'adresse qui s'affiche doit correspondre au site officiel.</li>
  <li><strong>Une demande inhabituelle</strong> : changement de RIB, carte cadeau, identifiants, pièce jointe inattendue.</li>
  <li><strong>Des détails qui clochent</strong> : formule impersonnelle, fautes, logo approximatif.</li>
</ul>
<h3>Le bon réflexe</h3>
<p>En cas de doute, ne cliquez pas : vérifiez par un autre canal (téléphone, intranet, accès direct au site) et <strong>signalez</strong> le message à l'équipe sécurité. Un signalement rapide protège aussi vos collègues.</p>
$body$, 10, 1),

('00000000-0000-4000-8000-000000000102',
 $$Des mots de passe solides et un gestionnaire$$,
 $$Créer, stocker et ne jamais réutiliser ses mots de passe.$$,
 $body$
<p>Un mot de passe réutilisé est le maillon faible : s'il fuit sur un site, les attaquants l'essaient partout ailleurs.</p>
<h3>Les règles essentielles</h3>
<ul>
  <li><strong>Longueur avant complexité</strong> : une phrase de passe de 4 à 5 mots aléatoires est plus robuste qu'un mot court truffé de symboles.</li>
  <li><strong>Un mot de passe unique par service</strong>, sans exception pour les comptes professionnels.</li>
  <li><strong>Un gestionnaire de mots de passe</strong> retient tout pour vous : vous n'avez plus qu'un mot de passe maître à mémoriser.</li>
  <li><strong>Ne communiquez jamais</strong> votre mot de passe, y compris au service informatique : il n'en a pas besoin.</li>
</ul>
$body$, 8, 2),

('00000000-0000-4000-8000-000000000103',
 $$L'authentification multifacteur (MFA)$$,
 $$Pourquoi un second facteur bloque l'essentiel des prises de compte.$$,
 $body$
<p>La MFA combine quelque chose que vous <em>savez</em> (mot de passe) avec quelque chose que vous <em>possédez</em> (téléphone, clé de sécurité). Même si votre mot de passe est volé, l'attaquant reste bloqué.</p>
<h3>Bonnes pratiques</h3>
<ul>
  <li>Préférez une application d'authentification ou une clé de sécurité au SMS.</li>
  <li><strong>Ne validez jamais une demande de connexion que vous n'avez pas initiée</strong> : c'est le signe que quelqu'un possède votre mot de passe. Refusez et prévenez la sécurité.</li>
  <li>Ne communiquez jamais un code à usage unique, même à quelqu'un qui se présente comme le support.</li>
</ul>
$body$, 7, 3),

('00000000-0000-4000-8000-000000000104',
 $$Sécurité au quotidien et en télétravail$$,
 $$Poste de travail, Wi-Fi, clés USB et appareils personnels.$$,
 $body$
<ul>
  <li><strong>Verrouillez votre session</strong> dès que vous quittez votre poste (Windows + L, Ctrl + Cmd + Q sur Mac).</li>
  <li><strong>Installez les mises à jour</strong> sans les repousser : elles corrigent des failles activement exploitées.</li>
  <li><strong>Évitez les Wi-Fi publics</strong> pour le travail, ou utilisez le VPN de l'entreprise.</li>
  <li><strong>Ne branchez pas de clé USB inconnue</strong> : une clé « trouvée » est un vecteur d'attaque classique.</li>
  <li><strong>Séparez usages pro et perso</strong> : pas de données de l'entreprise sur un service personnel.</li>
  <li><strong>Méfiez-vous des faux SMS de livraison</strong> : passez toujours par le site officiel du transporteur.</li>
</ul>
$body$, 8, 4),

('00000000-0000-4000-8000-000000000105',
 $$Signaler un incident : vite et sans culpabilité$$,
 $$Ce qu'il faut faire si vous avez cliqué ou si vous remarquez une anomalie.$$,
 $body$
<p>Tout le monde peut se faire piéger. Ce qui compte, c'est la <strong>rapidité du signalement</strong> : quelques minutes peuvent suffire à contenir une attaque.</p>
<h3>Si vous avez cliqué ou saisi des informations</h3>
<ol>
  <li>Prévenez immédiatement l'équipe sécurité ou le support informatique.</li>
  <li>Changez le mot de passe concerné depuis un appareil sûr.</li>
  <li>Ne supprimez pas le message : il sert à l'analyse.</li>
  <li>Si votre poste se comporte bizarrement, déconnectez-le du réseau sans l'éteindre.</li>
</ol>
<p>Un signalement n'est jamais une faute : c'est un geste qui protège toute l'organisation.</p>
$body$, 5, 5);

-- ---------------------------------------------------------------------------
-- Questions de quiz (options : tableau JSON, correct_index à partir de 0)
-- ---------------------------------------------------------------------------
INSERT INTO quiz_questions (course_id, position, prompt, options, correct_index, explanation) VALUES
('00000000-0000-4000-8000-000000000101', 1,
 $$Un e-mail du « Service informatique » vous demande de confirmer votre mot de passe sous 24 h. Que faites-vous ?$$,
 $$["Je clique et je confirme pour ne pas perdre mon accès", "Je réponds à l'e-mail avec mon mot de passe", "Je ne clique pas et je signale le message à l'équipe sécurité"]$$::jsonb, 2,
 $$Urgence + demande d'identifiants = phishing. Aucun service légitime ne vous demandera votre mot de passe.$$),
('00000000-0000-4000-8000-000000000101', 2,
 $$Comment vérifier où mène réellement un lien ?$$,
 $$["En le survolant pour afficher l'adresse réelle", "En regardant le texte du lien", "En cliquant pour voir"]$$::jsonb, 0,
 $$Le texte affiché peut être n'importe quoi ; seule l'adresse réelle, visible au survol, compte.$$),
('00000000-0000-4000-8000-000000000101', 3,
 $$Le nom de l'expéditeur affiché est celui de votre directeur. Est-ce une garantie ?$$,
 $$["Oui, le nom affiché est vérifié", "Non, le nom affiché peut être librement choisi par l'expéditeur"]$$::jsonb, 1,
 $$Le nom affiché se falsifie facilement : vérifiez l'adresse complète et, en cas de demande inhabituelle, confirmez par un autre canal.$$),

('00000000-0000-4000-8000-000000000102', 1,
 $$Quel est le mot de passe le plus robuste ?$$,
 $$["P@ssw0rd!", "Entreprise2026", "tulipe-cadran-orage-bambou"]$$::jsonb, 2,
 $$Une phrase de passe longue et aléatoire résiste bien mieux qu'un mot court prévisible, même avec des symboles.$$),
('00000000-0000-4000-8000-000000000102', 2,
 $$Le support informatique vous demande votre mot de passe par téléphone. Que faites-vous ?$$,
 $$["Je le donne, c'est le support", "Je refuse : le support n'a jamais besoin de mon mot de passe", "Je le donne puis je le change"]$$::jsonb, 1,
 $$Personne, pas même l'informatique, n'a besoin de votre mot de passe. C'est une technique classique d'ingénierie sociale.$$),
('00000000-0000-4000-8000-000000000102', 3,
 $$Pourquoi ne faut-il pas réutiliser un mot de passe ?$$,
 $$["Parce qu'une fuite sur un site compromet alors tous vos comptes", "Parce que c'est interdit par la loi", "Ce n'est pas un problème"]$$::jsonb, 0,
 $$Les attaquants testent automatiquement les identifiants fuités sur d'autres services (credential stuffing).$$),

('00000000-0000-4000-8000-000000000103', 1,
 $$Vous recevez une demande de validation MFA alors que vous n'essayez pas de vous connecter. Que faites-vous ?$$,
 $$["J'accepte pour faire cesser les notifications", "Je refuse et je préviens l'équipe sécurité", "J'ignore"]$$::jsonb, 1,
 $$Une demande non sollicitée signifie que quelqu'un connaît votre mot de passe : refusez, changez-le et signalez.$$),
('00000000-0000-4000-8000-000000000103', 2,
 $$Quel second facteur est généralement le plus sûr ?$$,
 $$["Le SMS", "Une application d'authentification ou une clé de sécurité", "Une question secrète"]$$::jsonb, 1,
 $$Les SMS peuvent être détournés (SIM swapping) ; une application ou une clé physique est plus robuste.$$),
('00000000-0000-4000-8000-000000000103', 3,
 $$Un interlocuteur vous demande de lui lire le code reçu sur votre téléphone. C'est :$$,
 $$["Normal s'il se présente comme le support", "Une tentative de fraude"]$$::jsonb, 1,
 $$Un code à usage unique ne se communique jamais, à personne.$$),

('00000000-0000-4000-8000-000000000104', 1,
 $$Vous trouvez une clé USB sur le parking. Que faites-vous ?$$,
 $$["Je la branche pour trouver son propriétaire", "Je la remets au service informatique sans la brancher", "Je la garde"]$$::jsonb, 1,
 $$Une clé abandonnée peut contenir un logiciel malveillant qui s'exécute dès le branchement.$$),
('00000000-0000-4000-8000-000000000104', 2,
 $$Vous quittez votre poste pour un café de cinq minutes. Vous :$$,
 $$["Verrouillez votre session", "Laissez la session ouverte, c'est rapide"]$$::jsonb, 0,
 $$Quelques secondes suffisent pour envoyer un e-mail ou copier un fichier depuis une session ouverte.$$),
('00000000-0000-4000-8000-000000000104', 3,
 $$Pourquoi installer rapidement les mises à jour ?$$,
 $$["Pour avoir les nouvelles fonctionnalités", "Parce qu'elles corrigent des failles de sécurité exploitées par les attaquants"]$$::jsonb, 1,
 $$Les failles corrigées sont publiques : les attaquants ciblent en priorité les postes non à jour.$$),

('00000000-0000-4000-8000-000000000105', 1,
 $$Vous avez cliqué sur un lien suspect. Quelle est la priorité ?$$,
 $$["Ne rien dire pour éviter les reproches", "Supprimer l'e-mail", "Prévenir immédiatement l'équipe sécurité"]$$::jsonb, 2,
 $$La rapidité du signalement est le facteur clé pour limiter les dégâts.$$),
('00000000-0000-4000-8000-000000000105', 2,
 $$Faut-il supprimer l'e-mail suspect après l'avoir signalé ?$$,
 $$["Non, il est utile à l'analyse tant que la sécurité ne dit pas le contraire", "Oui, immédiatement"]$$::jsonb, 0,
 $$L'e-mail permet d'identifier l'attaque et de protéger les autres destinataires.$$);

-- ---------------------------------------------------------------------------
-- Modèles de simulation de phishing (génériques, sans marque réelle)
-- Variables : {{name}} (prénom/nom de la cible), {{link}} (lien de suivi)
-- ---------------------------------------------------------------------------
INSERT INTO phishing_templates (name, subject, sender_name, body_html, difficulty, learning_course_id) VALUES
($$Expiration du mot de passe$$,
 $$Action requise : votre mot de passe expire aujourd'hui$$,
 $$Service informatique$$,
 $body$<p>Bonjour {{name}},</p>
<p>Votre mot de passe expire aujourd'hui. Sans action de votre part, votre accès sera suspendu ce soir.</p>
<p><a href="{{link}}">Conserver mon mot de passe actuel</a></p>
<p>Le service informatique</p>$body$,
 'facile', '00000000-0000-4000-8000-000000000101'),

($$Document partagé$$,
 $$Un document vous a été partagé : « Primes et objectifs »$$,
 $$Espace documentaire$$,
 $body$<p>Bonjour {{name}},</p>
<p>Un collègue a partagé avec vous le document <strong>« Primes et objectifs »</strong>.</p>
<p><a href="{{link}}">Ouvrir le document</a></p>
<p>Ce lien expire dans 48 heures.</p>$body$,
 'moyen', '00000000-0000-4000-8000-000000000101'),

($$Facture fournisseur en attente$$,
 $$Relance : facture impayée n° 2026-1187$$,
 $$Comptabilité fournisseurs$$,
 $body$<p>Bonjour {{name}},</p>
<p>Sauf erreur de notre part, la facture n° 2026-1187 reste impayée. Merci de la consulter et de valider le règlement au plus vite afin d'éviter des pénalités.</p>
<p><a href="{{link}}">Consulter la facture</a></p>
<p>Cordialement,<br>Service comptabilité</p>$body$,
 'difficile', '00000000-0000-4000-8000-000000000105'),

($$Colis en attente$$,
 $$Votre colis n'a pas pu être livré$$,
 $$Service de livraison$$,
 $body$<p>Bonjour {{name}},</p>
<p>Nous n'avons pas pu livrer votre colis. Des frais de réexpédition de 1,99 € sont nécessaires pour programmer une nouvelle livraison.</p>
<p><a href="{{link}}">Programmer la livraison</a></p>$body$,
 'facile', '00000000-0000-4000-8000-000000000104');

-- ---------------------------------------------------------------------------
-- Boîte à outils
-- ---------------------------------------------------------------------------
INSERT INTO toolkit_resources (category, title, summary, body_html, external_url, position) VALUES
('Guides', $$Checklist : mots de passe$$,
 $$Les règles à appliquer et à diffuser à toutes les équipes.$$,
 $body$<ul>
<li>Un mot de passe unique par service.</li>
<li>12 caractères minimum, idéalement une phrase de passe.</li>
<li>Un gestionnaire de mots de passe déployé pour tous.</li>
<li>MFA activée sur la messagerie, le VPN et les outils d'administration.</li>
<li>Comptes par défaut désactivés ou renommés, mots de passe d'usine changés.</li>
</ul>$body$, NULL, 1),
('Guides', $$Activer la MFA sur les comptes critiques$$,
 $$Par où commencer pour généraliser le second facteur.$$,
 $body$<ol>
<li>Messagerie et suite collaborative.</li>
<li>Accès distants : VPN, bureaux à distance.</li>
<li>Comptes d'administration et consoles cloud.</li>
<li>Outils financiers : banque, paie, facturation.</li>
</ol><p>Privilégiez les applications d'authentification ou les clés de sécurité ; réservez le SMS aux cas de repli.</p>$body$, NULL, 2),
('Procédures', $$Que faire après un clic sur un lien suspect$$,
 $$Procédure réflexe à afficher et à partager.$$,
 $body$<ol>
<li>Prévenir l'équipe sécurité ou le support (sans attendre).</li>
<li>Changer le mot de passe concerné depuis un autre appareil.</li>
<li>Conserver le message pour analyse.</li>
<li>Si le poste semble compromis : le déconnecter du réseau, sans l'éteindre.</li>
</ol>$body$, NULL, 1),
('Procédures', $$Vérifier une demande de changement de RIB$$,
 $$Contrer la fraude au faux fournisseur ou au faux dirigeant.$$,
 $body$<ul>
<li>Toute demande de changement de coordonnées bancaires est vérifiée par un rappel, au numéro déjà connu (jamais celui du message).</li>
<li>Double validation obligatoire au-delà d'un montant défini.</li>
<li>L'urgence et la confidentialité exigées sont des signaux d'alerte.</li>
</ul>$body$, NULL, 2),
('Ressources externes', $$Cybermalveillance.gouv.fr$$,
 $$Assistance aux victimes, fiches réflexes et kit de sensibilisation du dispositif national.$$,
 '', 'https://www.cybermalveillance.gouv.fr', 1),
('Ressources externes', $$ANSSI : guides et bonnes pratiques$$,
 $$Guides de référence de l'Agence nationale de la sécurité des systèmes d'information.$$,
 '', 'https://cyber.gouv.fr', 2);
