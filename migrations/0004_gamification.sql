-- Vigie — gamification, exercices interactifs et nouveaux modules
-- SPDX-License-Identifier: Apache-2.0
-- Contenus originaux, réutilisables sous licence Apache 2.0.

-- ---------------------------------------------------------------------------
-- Points, badges, exercices
-- ---------------------------------------------------------------------------
CREATE TABLE user_points (
    id          BIGSERIAL PRIMARY KEY,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    points      INT  NOT NULL,
    reason      TEXT NOT NULL,          -- module_valide, sans_faute, exercice, signalement…
    ref         TEXT NOT NULL,          -- identifiant de l'objet récompensé
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, reason, ref)       -- une récompense n'est jamais attribuée deux fois
);
CREATE INDEX user_points_tenant_idx ON user_points(tenant_id);

CREATE TABLE user_badges (
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    badge      TEXT NOT NULL,
    earned_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, badge)
);

CREATE TABLE exercises (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    course_id  UUID NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    position   INT  NOT NULL DEFAULT 0,
    kind       TEXT NOT NULL CHECK (kind IN ('spot', 'truefalse', 'scenario')),
    title      TEXT NOT NULL,
    intro      TEXT NOT NULL DEFAULT '',
    data       JSONB NOT NULL
);
CREATE INDEX exercises_course_idx ON exercises(course_id, position);

CREATE TABLE exercise_results (
    user_id       UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    exercise_id   UUID NOT NULL REFERENCES exercises(id) ON DELETE CASCADE,
    best_score    INT  NOT NULL,
    attempts      INT  NOT NULL DEFAULT 1,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, exercise_id)
);

-- ---------------------------------------------------------------------------
-- Animations dans les modules existants
-- ---------------------------------------------------------------------------
UPDATE courses SET content_html = $anim$
<figure class="anim anim-hook" aria-labelledby="fig-hook">
  <svg viewBox="0 0 320 150" role="img" aria-label="Un hameçon descend vers une enveloppe et l'emporte">
    <rect x="0" y="96" width="320" height="54" fill="#CFE2E4"/>
    <path d="M0 96 Q40 88 80 96 T160 96 T240 96 T320 96" fill="none" stroke="#1F4FA0" stroke-width="2"/>
    <g class="hook">
      <line x1="160" y1="-80" x2="160" y2="64" stroke="#12324A" stroke-width="2"/>
      <path d="M160 64 v14 a8 8 0 1 1 -14 -4" fill="none" stroke="#12324A" stroke-width="3" stroke-linecap="round"/>
    </g>
    <g class="mail">
      <rect x="128" y="104" width="64" height="40" fill="#fff" stroke="#12324A" stroke-width="2"/>
      <path d="M128 104 L160 128 L192 104" fill="none" stroke="#12324A" stroke-width="2"/>
    </g>
  </svg>
  <figcaption id="fig-hook">L'hameçonnage : un appât attractif pour vous faire mordre.</figcaption>
</figure>
$anim$ || content_html || $anim$
<h3>Démonstration : le lien qui ment</h3>
<p>Survolez ce lien, ou placez-y le focus avec la touche Tab : son texte et sa destination n'ont rien à voir.</p>
<p class="link-demo-wrap"><span class="link-demo" tabindex="0">Conserver mon mot de passe actuel<span class="link-real" role="tooltip">http://mon-entreprise.secure-login.example/maj?id=4471</span></span></p>
<p>Le vrai domaine est la partie juste avant le premier « / » : ici <strong>secure-login.example</strong>, et non le site de votre entreprise.</p>
$anim$
WHERE id = '00000000-0000-4000-8000-000000000101';

UPDATE courses SET content_html = content_html || $anim$
<h3>Combien de temps pour deviner ?</h3>
<figure class="anim anim-crack" aria-labelledby="fig-crack">
  <div class="crack-row"><code>P@ssw0rd!</code><span class="crack-bar"><span class="w-2"></span></span><span class="crack-time">Quelques secondes</span></div>
  <div class="crack-row"><code>Entreprise2026</code><span class="crack-bar"><span class="w-20"></span></span><span class="crack-time">Quelques heures</span></div>
  <div class="crack-row"><code>tulipe-cadran-orage-bambou</code><span class="crack-bar"><span class="w-100"></span></span><span class="crack-time">Des siècles</span></div>
  <figcaption id="fig-crack">Ordres de grandeur pour une attaque hors ligne. Les mots de passe courants, même « complexes », figurent dans les dictionnaires des attaquants.</figcaption>
</figure>
$anim$
WHERE id = '00000000-0000-4000-8000-000000000102';

UPDATE courses SET content_html = $anim$
<figure class="anim anim-mfa" aria-labelledby="fig-mfa">
  <svg viewBox="0 0 320 145" role="img" aria-label="Deux clés, le mot de passe et le téléphone, sont nécessaires pour ouvrir le cadenas">
    <g class="shackle"><path d="M136 62 V42 a24 24 0 0 1 48 0 V62" fill="none" stroke="#12324A" stroke-width="8"/></g>
    <rect x="124" y="60" width="72" height="58" rx="6" fill="#1F4FA0"/>
    <circle cx="146" cy="88" r="6" fill="#EEF3F4"/><circle cx="174" cy="88" r="6" fill="#EEF3F4"/>
    <g class="key key-1"><circle cx="40" cy="88" r="10" fill="none" stroke="#B26B00" stroke-width="5"/><line x1="50" y1="88" x2="92" y2="88" stroke="#B26B00" stroke-width="5"/></g>
    <g class="key key-2"><rect x="232" y="72" width="22" height="34" rx="3" fill="none" stroke="#0B7A53" stroke-width="4"/><line x1="226" y1="88" x2="198" y2="88" stroke="#0B7A53" stroke-width="5"/></g>
    <text x="14" y="134" font-size="12" fill="#12324A">mot de passe</text><text x="238" y="134" font-size="12" fill="#12324A">téléphone</text>
  </svg>
  <figcaption id="fig-mfa">Avec la MFA, un mot de passe volé ne suffit plus : il faut aussi votre téléphone.</figcaption>
</figure>
$anim$ || content_html
WHERE id = '00000000-0000-4000-8000-000000000103';

UPDATE courses SET content_html = $anim$
<figure class="anim anim-clock" aria-labelledby="fig-clock">
  <svg viewBox="0 0 160 160" role="img" aria-label="Un compte à rebours rappelle que chaque minute compte">
    <circle cx="80" cy="80" r="62" fill="none" stroke="#D5DEE4" stroke-width="12"/>
    <circle class="ring" cx="80" cy="80" r="62" fill="none" stroke="#C8102E" stroke-width="12" stroke-linecap="round" transform="rotate(-90 80 80)"/>
    <text x="80" y="76" text-anchor="middle" font-size="20" font-weight="700" fill="#12324A">Chaque</text>
    <text x="80" y="100" text-anchor="middle" font-size="20" font-weight="700" fill="#12324A">minute</text>
  </svg>
  <figcaption id="fig-clock">Plus le signalement est rapide, plus l'attaque est facile à contenir.</figcaption>
</figure>
$anim$ || content_html
WHERE id = '00000000-0000-4000-8000-000000000105';

-- ---------------------------------------------------------------------------
-- Nouveaux modules
-- ---------------------------------------------------------------------------
INSERT INTO courses (id, title, summary, content_html, duration_minutes, position) VALUES
('00000000-0000-4000-8000-000000000106',
 $$Ingénierie sociale et fraude au président$$,
 $$Quand l'attaquant ne pirate pas un ordinateur, mais votre confiance.$$,
 $body$
<p>L'ingénierie sociale exploite des ressorts humains plutôt que des failles techniques : l'autorité, l'urgence, la confidentialité, la flatterie ou la peur de mal faire.</p>
<h3>La fraude au président</h3>
<p>Un « dirigeant » vous contacte, souvent par e-mail ou par téléphone, pour une opération <strong>urgente et confidentielle</strong> : un virement pour un rachat, un règlement à un nouveau fournisseur. Il insiste pour que vous n'en parliez à personne.</p>
<h3>Les signaux d'alerte</h3>
<ul>
  <li>Une demande qui sort des procédures habituelles.</li>
  <li>L'urgence, la pression, voire la menace (« vous en serez tenu responsable »).</li>
  <li>Le secret demandé, y compris vis-à-vis de votre hiérarchie directe.</li>
  <li>Un nouvel interlocuteur ou de nouvelles coordonnées bancaires.</li>
</ul>
<h3>Le bon réflexe</h3>
<p>Aucune urgence ne justifie de contourner une procédure. <strong>Rappelez la personne au numéro que vous connaissez déjà</strong>, jamais à celui donné dans le message, et appliquez la double validation prévue pour les paiements.</p>
$body$, 8, 6),

('00000000-0000-4000-8000-000000000107',
 $$QR codes piégés et SMS frauduleux$$,
 $$Le phishing ne passe pas que par e-mail : il se cache aussi dans un QR code ou un SMS.$$,
 $body$
<figure class="anim anim-qr" aria-labelledby="fig-qr">
  <svg viewBox="0 0 220 150" role="img" aria-label="Un faux QR code autocollant vient recouvrir le vrai">
    <rect x="60" y="20" width="100" height="100" fill="#fff" stroke="#12324A" stroke-width="2"/>
    <g fill="#12324A"><rect x="68" y="28" width="24" height="24"/><rect x="128" y="28" width="24" height="24"/><rect x="68" y="88" width="24" height="24"/><rect x="100" y="60" width="10" height="10"/><rect x="116" y="74" width="10" height="10"/><rect x="132" y="92" width="14" height="14"/></g>
    <g class="sticker"><rect x="56" y="16" width="108" height="108" fill="#F2B800" opacity="0.95"/><g fill="#12324A"><rect x="66" y="26" width="26" height="26"/><rect x="128" y="26" width="26" height="26"/><rect x="66" y="88" width="26" height="26"/><rect x="98" y="62" width="14" height="14"/><rect x="120" y="96" width="12" height="12"/></g></g>
  </svg>
  <figcaption id="fig-qr">Un simple autocollant suffit à remplacer un QR code légitime.</figcaption>
</figure>
<p>Le <strong>quishing</strong> (phishing par QR code) et le <strong>smishing</strong> (par SMS) contournent les filtres de messagerie et visent le téléphone, où l'adresse complète d'un lien est plus difficile à lire.</p>
<h3>Où les trouve-t-on ?</h3>
<ul>
  <li>Autocollants collés sur des parcmètres, des bornes de recharge ou des affiches.</li>
  <li>QR codes dans un e-mail ou un courrier « officiel » pour « sécuriser votre compte ».</li>
  <li>SMS de livraison, d'amende impayée ou de remboursement.</li>
</ul>
<h3>Les bons réflexes</h3>
<ul>
  <li>Avant d'ouvrir le lien d'un QR code, lisez l'adresse que votre téléphone affiche.</li>
  <li>Méfiez-vous d'un QR code collé par-dessus un autre.</li>
  <li>Ne saisissez jamais d'identifiants ou de coordonnées bancaires après avoir scanné un QR code reçu par e-mail.</li>
  <li>Pour un colis ou une amende, passez par le site officiel en tapant son adresse vous-même.</li>
</ul>
$body$, 7, 7),

('00000000-0000-4000-8000-000000000108',
 $$Deepfakes, IA et voix clonées$$,
 $$Une voix ou un visage familier ne prouvent plus l'identité de votre interlocuteur.$$,
 $body$
<figure class="anim anim-voice" aria-labelledby="fig-voice">
  <svg viewBox="0 0 240 90" role="img" aria-label="Une onde sonore représente une voix imitée">
    <g fill="#1F4FA0"><rect class="v1" x="20" y="30" width="10" height="30"/><rect class="v2" x="40" y="20" width="10" height="50"/><rect class="v3" x="60" y="35" width="10" height="20"/><rect class="v1" x="80" y="15" width="10" height="60"/><rect class="v2" x="100" y="28" width="10" height="34"/><rect class="v3" x="120" y="22" width="10" height="46"/><rect class="v1" x="140" y="34" width="10" height="22"/><rect class="v2" x="160" y="18" width="10" height="54"/><rect class="v3" x="180" y="30" width="10" height="30"/><rect class="v1" x="200" y="25" width="10" height="40"/></g>
  </svg>
  <figcaption id="fig-voice">Quelques secondes d'enregistrement suffisent à imiter une voix de façon convaincante.</figcaption>
</figure>
<p>Les outils d'intelligence artificielle permettent d'imiter une voix à partir de quelques secondes d'enregistrement, ou de produire une vidéo truquée en temps réel. Les fraudeurs s'en servent pour se faire passer pour un dirigeant, un collègue ou un proche.</p>
<h3>Les signaux d'alerte</h3>
<ul>
  <li>Un appel ou une visioconférence inattendus, avec une demande urgente d'argent ou d'accès.</li>
  <li>Un interlocuteur qui refuse de raccrocher ou d'être rappelé.</li>
  <li>Une image ou un son légèrement décalés, une mauvaise qualité « justifiée » par la connexion.</li>
</ul>
<h3>Les bons réflexes</h3>
<ul>
  <li>Raccrochez et rappelez la personne par un canal que vous connaissez déjà.</li>
  <li>Posez une question dont seule la vraie personne connaît la réponse.</li>
  <li>Ne publiez pas d'enregistrements de votre voix sans nécessité.</li>
  <li>N'entrez jamais de données confidentielles de l'entreprise dans un outil d'IA non autorisé.</li>
</ul>
$body$, 7, 8),

('00000000-0000-4000-8000-000000000109',
 $$Protéger les données personnelles au quotidien$$,
 $$Les bons gestes pour respecter le RGPD sans être juriste.$$,
 $body$
<p>Vous manipulez chaque jour des données personnelles : celles de vos collègues, des clients, des candidats. Les protéger est une obligation légale (RGPD) et une question de confiance.</p>
<h3>Les principes à retenir</h3>
<ul>
  <li><strong>Le strict nécessaire</strong> : ne collectez et ne conservez que ce qui est utile.</li>
  <li><strong>Le bon destinataire</strong> : vérifiez les destinataires avant d'envoyer un fichier, surtout en réponse à tous.</li>
  <li><strong>Le bon outil</strong> : pas de données de l'entreprise sur une messagerie ou un stockage personnels.</li>
  <li><strong>La bonne durée</strong> : supprimez ce qui n'est plus utile, selon les durées fixées par votre organisation.</li>
</ul>
<h3>En cas d'erreur</h3>
<p>Un fichier envoyé à la mauvaise personne, un ordinateur perdu : prévenez immédiatement votre délégué à la protection des données (DPO) ou l'équipe sécurité. L'organisation dispose de <strong>72 heures</strong> pour notifier certaines violations à la CNIL.</p>
$body$, 6, 9);

INSERT INTO quiz_questions (course_id, position, prompt, options, correct_index, explanation) VALUES
('00000000-0000-4000-8000-000000000106', 1,
 $$Le « directeur financier » vous demande par e-mail un virement urgent et confidentiel. Que faites-vous ?$$,
 $$["J'exécute vite, il est pressé", "Je le rappelle au numéro que je connais déjà et j'applique la double validation", "Je réponds à l'e-mail pour demander confirmation"]$$::jsonb, 1,
 $$Répondre à l'e-mail confirme l'échange avec le fraudeur. Seul un rappel par un canal connu vérifie l'identité.$$),
('00000000-0000-4000-8000-000000000106', 2,
 $$Quel ressort la fraude au président utilise-t-elle le plus ?$$,
 $$["La curiosité", "L'autorité et l'urgence", "L'humour"]$$::jsonb, 1,
 $$L'autorité du « dirigeant » et l'urgence poussent à contourner les procédures.$$),
('00000000-0000-4000-8000-000000000106', 3,
 $$On vous demande de ne parler de l'opération à personne. C'est :$$,
 $$["Normal pour un dossier sensible", "Un signal d'alerte majeur"]$$::jsonb, 1,
 $$Le secret sert à vous isoler pour empêcher toute vérification.$$),

('00000000-0000-4000-8000-000000000107', 1,
 $$Un autocollant QR code est collé sur un parcmètre. Avant de payer :$$,
 $$["Je scanne et je paie, c'est plus rapide", "Je vérifie l'adresse affichée et je préfère l'application ou le site officiel"]$$::jsonb, 1,
 $$Les faux autocollants redirigent vers des sites qui volent les coordonnées bancaires.$$),
('00000000-0000-4000-8000-000000000107', 2,
 $$Un SMS vous réclame 1,50 € pour relivrer un colis. Que faites-vous ?$$,
 $$["Je clique et je paie", "Je vérifie le suivi sur le site officiel du transporteur, en tapant son adresse moi-même"]$$::jsonb, 1,
 $$Les petits montants servent à récupérer votre carte bancaire.$$),
('00000000-0000-4000-8000-000000000107', 3,
 $$Pourquoi les QR codes plaisent-ils aux fraudeurs ?$$,
 $$["Ils contournent les filtres de messagerie et cachent l'adresse réelle", "Ils sont chiffrés"]$$::jsonb, 0,
 $$Un QR code est une image : les filtres le lisent mal, et l'utilisateur ne voit pas l'adresse avant de scanner.$$),

('00000000-0000-4000-8000-000000000108', 1,
 $$La voix de votre directrice vous demande au téléphone un transfert urgent. La voix est parfaitement reconnaissable. Que faites-vous ?$$,
 $$["J'obéis, c'est bien sa voix", "Je raccroche et je la rappelle à son numéro habituel"]$$::jsonb, 1,
 $$Une voix peut être clonée par l'IA. Rappeler par un canal connu reste la seule vérification fiable.$$),
('00000000-0000-4000-8000-000000000108', 2,
 $$Peut-on coller un contrat client dans un outil d'IA grand public pour le résumer ?$$,
 $$["Oui, c'est pratique", "Non, sauf outil explicitement autorisé par l'entreprise"]$$::jsonb, 1,
 $$Les données saisies peuvent être conservées ou réutilisées par le service.$$),
('00000000-0000-4000-8000-000000000108', 3,
 $$Lors d'une visioconférence, l'image saccade et votre interlocuteur refuse de changer d'outil. C'est :$$,
 $$["Un simple problème de réseau", "Un signal possible de deepfake à vérifier par un autre canal"]$$::jsonb, 1,
 $$Les défauts d'image et le refus de vérification sont des signaux à prendre au sérieux.$$),

('00000000-0000-4000-8000-000000000109', 1,
 $$Vous avez envoyé par erreur un fichier de salaires à un prestataire. Que faites-vous ?$$,
 $$["Rien, il ne l'ouvrira peut-être pas", "Je préviens immédiatement le DPO ou l'équipe sécurité"]$$::jsonb, 1,
 $$Certaines violations doivent être notifiées à la CNIL sous 72 heures : chaque minute compte.$$),
('00000000-0000-4000-8000-000000000109', 2,
 $$Peut-on stocker la liste des clients sur sa messagerie personnelle pour travailler le week-end ?$$,
 $$["Oui, si c'est temporaire", "Non, les données restent dans les outils de l'entreprise"]$$::jsonb, 1,
 $$Un outil personnel échappe à toutes les protections de l'entreprise.$$),
('00000000-0000-4000-8000-000000000109', 3,
 $$Quel principe du RGPD invite à ne collecter que l'utile ?$$,
 $$["La minimisation", "La portabilité"]$$::jsonb, 0,
 $$La minimisation limite les données, donc les risques en cas de fuite.$$);

-- ---------------------------------------------------------------------------
-- Exercices interactifs
-- ---------------------------------------------------------------------------
-- spot      : repérer les indices (parts.clue = true) dans un message.
-- truefalse : une série d'affirmations, vraies ou fausses.
-- scenario  : une mise en situation à embranchements.
INSERT INTO exercises (course_id, position, kind, title, intro, data) VALUES
('00000000-0000-4000-8000-000000000101', 1, 'spot',
 $$Repérez les 5 indices$$,
 $$Cliquez sur chaque élément suspect de cet e-mail, puis validez. Attention : certains éléments sont normaux.$$,
 $json${"rows": [
   {"label": "De", "parts": [
     {"id": "a", "text": "Service informatique", "clue": false, "why": "Le nom affiché est banal : à lui seul, il ne prouve rien."},
     {"id": "b", "text": "<support@mon-entrepise-it.example>", "clue": true, "why": "Le domaine imite celui de l'entreprise, avec une faute : « entrepise »."}]},
   {"label": "Objet", "parts": [
     {"id": "c", "text": "URGENT : votre compte sera suspendu sous 2 heures", "clue": true, "why": "L'urgence et la menace visent à vous faire agir sans réfléchir."}]},
   {"parts": [
     {"id": "d", "text": "Bonjour cher utilisateur,", "clue": true, "why": "Une formule impersonnelle : votre vrai service informatique connaît votre nom."}]},
   {"parts": [
     {"id": "e", "text": "Suite à une mise à jour de sécurité, merci de confirmer vos identifiants.", "clue": true, "why": "Aucun service légitime ne vous demande vos identifiants par e-mail."}]},
   {"parts": [
     {"id": "f", "text": "Confirmer mon compte", "clue": true, "why": "Ce bouton mène à une adresse étrangère à l'entreprise : survolez toujours avant de cliquer."}]},
   {"parts": [
     {"id": "g", "text": "Cordialement, l'équipe support", "clue": false, "why": "Une signature ordinaire, présente dans les vrais e-mails comme dans les faux."}]}
 ]}$json$::jsonb),

('00000000-0000-4000-8000-000000000101', 2, 'truefalse',
 $$Vrai ou faux : le phishing$$,
 $$Pour chaque affirmation, choisissez vrai ou faux.$$,
 $json${"items": [
   {"id": "t1", "statement": "Un e-mail sans faute d'orthographe peut être un phishing.", "answer": true, "why": "Les attaquants utilisent désormais l'IA : des messages impeccables ne sont pas une garantie."},
   {"id": "t2", "statement": "Le cadenas dans la barre d'adresse prouve que le site est légitime.", "answer": false, "why": "Le cadenas indique une connexion chiffrée, pas l'identité honnête du site. Les sites de phishing en ont aussi."},
   {"id": "t3", "statement": "Signaler un message suspect est utile même si je n'ai pas cliqué.", "answer": true, "why": "Votre signalement permet de bloquer le message pour vos collègues."}
 ]}$json$::jsonb),

('00000000-0000-4000-8000-000000000102', 1, 'truefalse',
 $$Vrai ou faux : idées reçues sur les mots de passe$$,
 $$Démêlez le vrai du faux.$$,
 $json${"items": [
   {"id": "t1", "statement": "Changer un seul caractère d'un ancien mot de passe suffit.", "answer": false, "why": "Les attaquants testent automatiquement ces variantes (« Motdepasse1 », « Motdepasse2 »…)."},
   {"id": "t2", "statement": "Un gestionnaire de mots de passe est plus sûr que de tout retenir.", "answer": true, "why": "Il permet des mots de passe longs et uniques pour chaque service."},
   {"id": "t3", "statement": "Une phrase de passe de quatre mots au hasard est plus robuste que « P@ssw0rd! ».", "answer": true, "why": "La longueur et le hasard comptent plus que les symboles."}
 ]}$json$::jsonb),

('00000000-0000-4000-8000-000000000103', 1, 'scenario',
 $$23 h 12 : votre téléphone vibre$$,
 $$Une mise en situation : à vous de décider.$$,
 $json${"start": "n1", "nodes": {
   "n1": {"text": "Il est 23 h 12. Votre téléphone affiche une demande de connexion à votre messagerie professionnelle. Vous n'essayez pas de vous connecter.", "choices": [
     {"label": "J'approuve pour que ça s'arrête", "next": "n2", "good": false, "feedback": "C'est exactement ce que l'attaquant espère : il connaît votre mot de passe et mise sur votre lassitude."},
     {"label": "Je refuse la demande", "next": "n3", "good": true, "feedback": "Bon réflexe : vous bloquez l'attaque."}]},
   "n2": {"text": "Les demandes cessent… car l'attaquant est connecté. Que faites-vous maintenant ?", "choices": [
     {"label": "Je préviens immédiatement l'équipe sécurité", "next": "fin", "good": true, "feedback": "Bien : l'équipe peut couper la session et changer vos accès."},
     {"label": "J'attends demain pour voir", "next": "fin", "good": false, "feedback": "Chaque heure compte : l'attaquant peut lire et envoyer des e-mails en votre nom."}]},
   "n3": {"text": "Quelques minutes plus tard, une nouvelle demande arrive. Que faites-vous ?", "choices": [
     {"label": "Je refuse encore, et je change mon mot de passe et préviens la sécurité", "next": "fin", "good": true, "feedback": "Parfait : la demande prouve que votre mot de passe est connu. Il faut le changer."},
     {"label": "Je refuse et je n'y pense plus", "next": "fin", "good": false, "feedback": "Refuser est bien, mais votre mot de passe reste compromis : changez-le et signalez."}]},
   "fin": {"text": "Retenez : une demande de validation que vous n'avez pas lancée signifie que quelqu'un connaît votre mot de passe.", "choices": []}
 }}$json$::jsonb),

('00000000-0000-4000-8000-000000000104', 1, 'truefalse',
 $$Vrai ou faux : au quotidien$$,
 $$Vrai ou faux ?$$,
 $json${"items": [
   {"id": "t1", "statement": "Le Wi-Fi gratuit d'un café convient pour consulter des documents de travail sans VPN.", "answer": false, "why": "Un réseau public peut être espionné ou imité : utilisez le VPN de l'entreprise."},
   {"id": "t2", "statement": "Verrouiller sa session prend une seconde (Windows + L).", "answer": true, "why": "Un geste simple qui évite qu'un tiers utilise votre poste."},
   {"id": "t3", "statement": "Repousser les mises à jour n'a pas de conséquence.", "answer": false, "why": "Les mises à jour corrigent des failles activement exploitées."}
 ]}$json$::jsonb),

('00000000-0000-4000-8000-000000000105', 1, 'scenario',
 $$Oups, j'ai cliqué$$,
 $$Vous venez d'ouvrir le lien d'un e-mail suspect. Que faites-vous ?$$,
 $json${"start": "n1", "nodes": {
   "n1": {"text": "La page qui s'ouvre vous demande votre mot de passe. Vous réalisez que l'adresse est étrange.", "choices": [
     {"label": "Je ferme la page sans rien saisir et je signale", "next": "n2", "good": true, "feedback": "Parfait : vous n'avez rien donné, et votre signalement protège les autres."},
     {"label": "J'ai déjà saisi mon mot de passe… je ne dis rien", "next": "n3", "good": false, "feedback": "Le silence laisse le temps à l'attaquant. Un signalement rapide n'est jamais une faute."}]},
   "n2": {"text": "L'équipe sécurité vous remercie et vous demande de conserver l'e-mail. Vous :", "choices": [
     {"label": "Le gardez tel quel", "next": "fin", "good": true, "feedback": "Bien : il sert à l'analyse et au blocage."},
     {"label": "Le supprimez pour être tranquille", "next": "fin", "good": false, "feedback": "Le message est utile à l'analyse : conservez-le tant que la sécurité ne dit pas le contraire."}]},
   "n3": {"text": "Une heure plus tard, des collègues reçoivent des e-mails étranges envoyés depuis votre adresse.", "choices": [
     {"label": "Je préviens immédiatement la sécurité et je change mon mot de passe", "next": "fin", "good": true, "feedback": "C'est le bon réflexe, même tardif : mieux vaut maintenant que jamais."}]},
   "fin": {"text": "Retenez : prévenez vite, changez le mot de passe, conservez le message. Personne ne vous le reprochera.", "choices": []}
 }}$json$::jsonb),

('00000000-0000-4000-8000-000000000106', 1, 'scenario',
 $$Le virement confidentiel$$,
 $$Vendredi, 17 h 40. Un e-mail du « président » arrive dans votre boîte.$$,
 $json${"start": "n1", "nodes": {
   "n1": {"text": "« Nous finalisons un rachat confidentiel. J'ai besoin d'un virement de 48 000 € avant 18 h. N'en parlez à personne, pas même à votre responsable. »", "choices": [
     {"label": "Je réponds pour demander des précisions", "next": "n2", "good": false, "feedback": "Répondre, c'est continuer l'échange avec le fraudeur, qui aura réponse à tout."},
     {"label": "J'appelle le président à son numéro habituel", "next": "n3", "good": true, "feedback": "Exactement : un canal que vous connaissez déjà est le seul moyen de vérifier."}]},
   "n2": {"text": "La réponse arrive aussitôt : « Pas le temps, c'est un ordre. Vous serez tenu responsable de l'échec de l'opération. »", "choices": [
     {"label": "Je fais le virement, je ne veux pas d'ennuis", "next": "fin", "good": false, "feedback": "La pression est l'arme du fraudeur. Aucune urgence ne justifie de sauter la procédure."},
     {"label": "J'applique la double validation et j'alerte mon responsable", "next": "fin", "good": true, "feedback": "Bien : la procédure vous protège, même face à l'autorité."}]},
   "n3": {"text": "Le président, joint à son numéro habituel, n'a jamais envoyé cet e-mail.", "choices": [
     {"label": "Je signale l'e-mail à l'équipe sécurité", "next": "fin", "good": true, "feedback": "Parfait : d'autres collègues l'ont peut-être reçu."}]},
   "fin": {"text": "Retenez : urgence + confidentialité + nouvelles coordonnées = arrêt immédiat et vérification par un canal connu.", "choices": []}
 }}$json$::jsonb),

('00000000-0000-4000-8000-000000000107', 1, 'spot',
 $$Ce SMS est-il fiable ?$$,
 $$Repérez les éléments suspects de ce SMS, puis validez.$$,
 $json${"rows": [
   {"label": "De", "parts": [
     {"id": "a", "text": "+33 7 56 xx xx xx", "clue": true, "why": "Un numéro de mobile ordinaire, pas un expéditeur identifié du transporteur."}]},
   {"parts": [
     {"id": "b", "text": "Votre colis est bloqué.", "clue": false, "why": "Une information banale, que l'on peut aussi recevoir légitimement."},
     {"id": "c", "text": "Des frais de 1,50 € sont nécessaires", "clue": true, "why": "Un petit montant pour obtenir vos coordonnées bancaires."},
     {"id": "d", "text": "sous 24 h", "clue": true, "why": "L'urgence pousse à agir sans vérifier."}]},
   {"parts": [
     {"id": "e", "text": "https://suivi-colis-livraison.example/xr8", "clue": true, "why": "Un domaine générique, qui n'est pas celui du transporteur."}]}
 ]}$json$::jsonb),

('00000000-0000-4000-8000-000000000108', 1, 'scenario',
 $$Un appel de la directrice$$,
 $$Votre téléphone sonne. C'est la voix de votre directrice.$$,
 $json${"start": "n1", "nodes": {
   "n1": {"text": "« Je suis en déplacement, mon téléphone est presque déchargé. Envoyez-moi tout de suite le code d'accès au coffre-fort numérique. »", "choices": [
     {"label": "Je donne le code, c'est bien sa voix", "next": "fin", "good": false, "feedback": "Une voix peut être clonée par l'IA en quelques secondes d'enregistrement. Elle ne prouve plus rien."},
     {"label": "Je propose de la rappeler à son numéro habituel", "next": "n2", "good": true, "feedback": "Bon réflexe : vous gardez la main sur la vérification."}]},
   "n2": {"text": "Elle insiste : « Impossible, rappelez-moi plutôt sur ce nouveau numéro. »", "choices": [
     {"label": "J'appelle le nouveau numéro", "next": "fin", "good": false, "feedback": "Le nouveau numéro est celui du fraudeur : la vérification n'en est pas une."},
     {"label": "Je refuse et je préviens la sécurité", "next": "fin", "good": true, "feedback": "Parfait : un vrai dirigeant comprendra toujours cette prudence."}]},
   "fin": {"text": "Retenez : face à une demande sensible, on vérifie par un canal que l'on connaît déjà, quelle que soit la voix ou le visage.", "choices": []}
 }}$json$::jsonb),

('00000000-0000-4000-8000-000000000109', 1, 'truefalse',
 $$Vrai ou faux : données personnelles$$,
 $$Vrai ou faux ?$$,
 $json${"items": [
   {"id": "t1", "statement": "Une adresse e-mail professionnelle nominative est une donnée personnelle.", "answer": true, "why": "Elle permet d'identifier une personne : elle est protégée par le RGPD."},
   {"id": "t2", "statement": "On peut garder indéfiniment les CV des candidats « au cas où ».", "answer": false, "why": "Les données doivent être supprimées après une durée définie et connue."},
   {"id": "t3", "statement": "Envoyer un fichier client au mauvais destinataire peut devoir être déclaré à la CNIL.", "answer": true, "why": "C'est une violation de données : prévenez le DPO sans attendre."}
 ]}$json$::jsonb);
