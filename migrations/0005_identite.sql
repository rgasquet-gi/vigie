-- Nouvelle identité : indigo et violet à la place du bleu marine et du jaune.

-- Couleur principale proposée aux nouveaux espaces (les espaces existants
-- gardent la leur).
ALTER TABLE tenants ALTER COLUMN primary_color SET DEFAULT '#4b3fd1';

-- Animations des cours : encre et bleu remplacés par l'indigo et le violet.
UPDATE courses
SET content_html = replace(replace(content_html, '#12324A', '#23215C'), '#1F4FA0', '#4B3FD1')
WHERE content_html LIKE '%#12324A%' OR content_html LIKE '%#1F4FA0%';
