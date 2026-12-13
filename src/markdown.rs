// SPDX-License-Identifier: Apache-2.0
//! Contenus rédigés dans l'éditeur : Markdown sûr et format texte des quiz.
//!
//! Le Markdown est converti en HTML par Vigie. Tout HTML saisi est affiché
//! comme du texte, les images sont remplacées par leur description et seuls
//! les liens `https:`, `http:` et `mailto:` sont conservés : un administrateur
//! d'espace ne peut pas injecter de balisage actif dans les pages de ses
//! collaborateurs.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Lien autorisé dans un contenu. `extra` accepte en plus une valeur exacte
/// (la variable `{{link}}` des modèles de simulation).
fn allowed_link(url: &str, extra: Option<&str>) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || extra.is_some_and(|e| url == e)
}

/// Convertit du Markdown en HTML sûr.
pub fn render(md: &str) -> String {
    render_with(md, None)
}

/// Variante des modules de formation : les lignes `::video <id> [<id des
/// sous-titres>]` insèrent un lecteur vidéo. `media` liste les médias de
/// l'espace (identifiant, nature) : toute autre référence est refusée.
pub fn render_course(md: &str, media: &[(uuid::Uuid, String)]) -> Result<String, String> {
    let kind_of = |id: &str| -> Option<&str> {
        let id = uuid::Uuid::parse_str(id).ok()?;
        media
            .iter()
            .find(|(m, _)| *m == id)
            .map(|(_, k)| k.as_str())
    };
    let mut players = Vec::new();
    let mut text = String::with_capacity(md.len());
    for (n, line) in md.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("::video") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let (video, captions) = match parts.as_slice() {
                [v] => (*v, None),
                [v, c] => (*v, Some(*c)),
                _ => return Err(format!("Ligne {} : écrivez « ::video <identifiant> », suivi au besoin de l'identifiant des sous-titres.", n + 1)),
            };
            if kind_of(video) != Some("video") {
                return Err(format!("Ligne {} : vidéo inconnue dans cet espace.", n + 1));
            }
            if let Some(c) = captions {
                if kind_of(c) != Some("captions") {
                    return Err(format!(
                        "Ligne {} : sous-titres inconnus dans cet espace.",
                        n + 1
                    ));
                }
            }
            // Identifiants validés ci-dessus : uniquement [0-9a-f-].
            let track = captions
                .map(|c| format!("<track kind=\"captions\" src=\"/media/{c}\" srclang=\"fr\" label=\"Français\" default>"))
                .unwrap_or_default();
            players.push(format!(
                "<figure class=\"video\"><video controls preload=\"metadata\" src=\"/media/{video}\">{track}Votre navigateur ne lit pas cette vidéo.</video></figure>"
            ));
            text.push_str(&format!("\n\nVIGIEVIDEO{}\n\n", players.len() - 1));
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    let mut html = render(&text);
    for (i, p) in players.iter().enumerate() {
        html = html.replace(&format!("<p>VIGIEVIDEO{i}</p>"), p);
    }
    Ok(html)
}

/// Variante des modèles de simulation : le lien `{{link}}` est accepté.
pub fn render_template(md: &str) -> String {
    // Le convertisseur encode les accolades dans les adresses : on les rétablit.
    render_with(md, Some("{{link}}")).replace("%7B%7Blink%7D%7D", "{{link}}")
}

fn render_with(md: &str, extra_link: Option<&str>) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let mut in_image = 0usize;
    let mut dropped_links = Vec::new();
    let events: Vec<Event> = Parser::new_ext(md, options)
        .filter_map(|event| match event {
            // HTML brut : affiché tel quel, comme du texte.
            Event::Html(html) | Event::InlineHtml(html) => Some(Event::Text(html)),
            Event::Start(Tag::Image { .. }) => {
                in_image += 1;
                None
            }
            Event::End(TagEnd::Image) => {
                in_image = in_image.saturating_sub(1);
                None
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let keep = allowed_link(&dest_url, extra_link);
                dropped_links.push(!keep);
                keep.then_some(Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                }))
            }
            Event::End(TagEnd::Link) => {
                let dropped = dropped_links.pop().unwrap_or(true);
                (!dropped).then_some(Event::End(TagEnd::Link))
            }
            Event::Text(t) if in_image > 0 => Some(Event::Text(t)),
            other => Some(other),
        })
        .collect();
    let mut html = String::with_capacity(md.len() * 2);
    pulldown_cmark::html::push_html(&mut html, events.into_iter());
    // Liens externes : nouvel onglet, sans transmettre de contexte.
    html.replace(
        "<a href=\"http",
        "<a rel=\"noopener noreferrer\" target=\"_blank\" href=\"http",
    )
}

// --- Quiz au format texte ----------------------------------------------------------

/// Question de quiz saisie dans l'éditeur.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub prompt: String,
    pub options: Vec<String>,
    pub correct: usize,
    pub explanation: String,
}

/// Lit le format de l'éditeur :
///
/// ```text
/// ? Que faire d'un e-mail douteux ?
/// - Cliquer pour vérifier
/// + Le signaler à l'équipe sécurité
/// - Le transférer à un collègue
/// > Signaler protège toute l'organisation.
/// ```
///
/// `+` marque la bonne réponse (une seule), `-` les autres, `>` l'explication.
/// Une ligne vide sépare deux questions.
pub fn parse_quiz(text: &str) -> Result<Vec<Question>, String> {
    let mut questions = Vec::new();
    let mut current: Option<(usize, Question, Option<usize>)> = None;
    let finish = |q: Option<(usize, Question, Option<usize>)>,
                  out: &mut Vec<Question>|
     -> Result<(), String> {
        if let Some((line, mut q, correct)) = q {
            if q.options.len() < 2 || q.options.len() > 6 {
                return Err(format!(
                    "Question de la ligne {line} : de 2 à 6 réponses attendues."
                ));
            }
            q.correct = correct.ok_or(format!(
                "Question de la ligne {line} : indiquez la bonne réponse par « + »."
            ))?;
            out.push(q);
        }
        Ok(())
    };
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let n = n + 1;
        if line.is_empty() {
            finish(current.take(), &mut questions)?;
            continue;
        }
        let (marker, rest) = line.split_at(1);
        let rest = rest.trim().to_string();
        if rest.chars().count() > 500 {
            return Err(format!("Ligne {n} : 500 caractères au plus."));
        }
        match marker {
            "?" => {
                finish(current.take(), &mut questions)?;
                if rest.is_empty() {
                    return Err(format!("Ligne {n} : question vide."));
                }
                current = Some((
                    n,
                    Question {
                        prompt: rest,
                        options: vec![],
                        correct: 0,
                        explanation: String::new(),
                    },
                    None,
                ));
            }
            "+" | "-" => {
                let Some((_, q, correct)) = current.as_mut() else {
                    return Err(format!("Ligne {n} : réponse sans question (commencez par « ? »)."));
                };
                if rest.is_empty() {
                    return Err(format!("Ligne {n} : réponse vide."));
                }
                if marker == "+" {
                    if correct.is_some() {
                        return Err(format!("Ligne {n} : une seule bonne réponse par question."));
                    }
                    *correct = Some(q.options.len());
                }
                q.options.push(rest);
            }
            ">" => {
                let Some((_, q, _)) = current.as_mut() else {
                    return Err(format!("Ligne {n} : explication sans question."));
                };
                if !q.explanation.is_empty() {
                    q.explanation.push(' ');
                }
                q.explanation.push_str(&rest);
            }
            _ => {
                return Err(format!(
                    "Ligne {n} : commencez par « ? » (question), « + » (bonne réponse), « - » (autre réponse) ou « > » (explication)."
                ))
            }
        }
        if questions.len() > 30 {
            return Err("30 questions au plus.".into());
        }
    }
    finish(current.take(), &mut questions)?;
    Ok(questions)
}

/// Écrit des questions au format de l'éditeur.
pub fn format_quiz(questions: &[Question]) -> String {
    questions
        .iter()
        .map(|q| {
            let mut out = format!("? {}\n", q.prompt);
            for (i, o) in q.options.iter().enumerate() {
                out.push_str(if i == q.correct { "+ " } else { "- " });
                out.push_str(o);
                out.push('\n');
            }
            if !q.explanation.is_empty() {
                out.push_str(&format!("> {}\n", q.explanation));
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_safe() {
        let html =
            render("# Titre\n\n**gras** <script>alert(1)</script>\n\n<img src=x onerror=alert(1)>");
        assert!(html.contains("<h1>Titre</h1>"));
        assert!(html.contains("<strong>gras</strong>"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn links_are_filtered() {
        let html = render("[ok](https://cyber.gouv.fr) [ko](javascript:alert(1)) [rel](/admin) ![img](https://x/p.png)");
        assert!(html.contains("href=\"https://cyber.gouv.fr\""));
        assert!(html.contains("rel=\"noopener noreferrer\""));
        assert!(!html.contains("javascript:"));
        assert!(!html.contains("href=\"/admin\""));
        assert!(!html.contains("<img"));
        assert!(html.contains("ko") && html.contains("img"));
        let tpl = render_template("[Voir le document]({{link}})");
        assert!(tpl.contains("href=\"{{link}}\""));
        assert!(!render("[x]({{link}})").contains("{{link}}\""));
    }

    #[test]
    fn video_directive() {
        let v = uuid::Uuid::new_v4();
        let c = uuid::Uuid::new_v4();
        let media = vec![(v, "video".to_string()), (c, "captions".to_string())];
        let html = render_course(&format!("Intro\n\n::video {v} {c}\n\nSuite"), &media).unwrap();
        assert!(html.contains(&format!(
            "<video controls preload=\"metadata\" src=\"/media/{v}\">"
        )));
        assert!(html.contains(&format!("src=\"/media/{c}\"")));
        assert!(html.contains("<p>Suite</p>"));
        assert!(render_course(&format!("::video {}", uuid::Uuid::new_v4()), &media).is_err());
        assert!(render_course(&format!("::video {c}"), &media).is_err());
        assert!(render_course("::video \"><script>", &media).is_err());
        // Texte ordinaire inchangé, HTML toujours neutralisé.
        assert!(!render_course("<script>x</script>", &media)
            .unwrap()
            .contains("<script"));
    }

    #[test]
    fn quiz_roundtrip() {
        let text = "? Que faire ?\n- Cliquer\n+ Signaler\n> Toujours signaler.\n\n? Vrai ou faux ?\n+ Vrai\n- Faux";
        let q = parse_quiz(text).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].correct, 1);
        assert_eq!(q[0].explanation, "Toujours signaler.");
        assert_eq!(parse_quiz(&format_quiz(&q)).unwrap(), q);
    }

    #[test]
    fn quiz_errors() {
        assert!(parse_quiz("? Q\n- a\n- b")
            .unwrap_err()
            .contains("bonne réponse"));
        assert!(parse_quiz("? Q\n+ a\n+ b")
            .unwrap_err()
            .contains("une seule"));
        assert!(parse_quiz("? Q\n+ a").unwrap_err().contains("de 2 à 6"));
        assert!(parse_quiz("- a").unwrap_err().contains("sans question"));
        assert!(parse_quiz("Q sans marque").unwrap_err().contains("Ligne 1"));
        assert_eq!(parse_quiz("").unwrap(), vec![]);
    }
}
