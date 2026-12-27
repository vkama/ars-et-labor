//! Idioma predominante de um projeto.
//!
//! O modelo ao vivo escolhe o idioma sozinho e, às vezes, passa a "traduzir" no meio da fala. O
//! de revisão obedece ao idioma pedido. Aqui se percebe quando o primeiro saiu do idioma.

use serde::{Deserialize, Serialize};

/// Só idiomas que os dois modelos conhecem.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "pt")]
    Portuguese,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "es")]
    Spanish,
    #[serde(rename = "fr")]
    French,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "it")]
    Italian,
}

/// Palavras por trecho analisado: uma frase curta em outro idioma já aparece.
const WINDOW: usize = 8;

impl Language {
    pub const ALL: [Language; 6] = [
        Language::Portuguese,
        Language::English,
        Language::Spanish,
        Language::French,
        Language::German,
        Language::Italian,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Language::Portuguese => "Português",
            Language::English => "Inglês",
            Language::Spanish => "Espanhol",
            Language::French => "Francês",
            Language::German => "Alemão",
            Language::Italian => "Italiano",
        }
    }

    /// Código que o modelo de revisão entende.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Language::Portuguese => "pt",
            Language::English => "en",
            Language::Spanish => "es",
            Language::French => "fr",
            Language::German => "de",
            Language::Italian => "it",
        }
    }

    /// Palavras de ligação, que aparecem em qualquer assunto. Termos soltos de outro idioma,
    /// como "deploy", não estão aqui.
    fn common(self) -> &'static str {
        match self {
            Language::Portuguese => {
                "a o os as um uma de do da dos das em no na nos nas que e é não se por para pra com \
                 mas mais como eu ele ela você nós eles isso isto esse essa este esta tem ter foi \
                 ser são era está tá já muito também quando então aí porque gente vai meu minha \
                 seu sua ao à pelo pela lá aqui só ou até nem me te lhe sim si"
            }
            Language::English => {
                "a an the is are was were of and to in that this it you he she we they not have has \
                 had for with on at what when where who how but so be been will would can could if \
                 there their my your his her its from about because do does did i as no or by me"
            }
            Language::Spanish => {
                "a el los las un una y en que no se por con para pero más como yo él ella usted \
                 nosotros ellos eso esto ese esa este esta es muy también cuando entonces porque \
                 hay fue ser son está ya al del de lo la le su mi si sí qué tiene o me te"
            }
            Language::French => {
                "a à le la les un une des du de et en que ne pas se par pour avec mais plus comme je \
                 il elle vous nous ils ce cette est sont était dans sur qui au aux on ça c j l d n \
                 qu y ou si me te"
            }
            Language::German => {
                "der die das ein eine einen und ist nicht ich du er sie wir ihr es zu in den dem mit \
                 auf für von aber auch wie wenn dass sind war haben hat wird kann noch nur so was"
            }
            Language::Italian => {
                "a il lo la gli le i un una di che e è non si per con ma più come io lui lei noi voi \
                 loro questo questa sono era del della nel al anche quando perché ha ho se o mi ti"
            }
        }
    }

    /// Verdadeiro se algum trecho de `text` está em outro idioma.
    pub(crate) fn is_foreign(self, text: &str) -> bool {
        let words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        let has = |language: Language, word: &str| {
            let mut common = language.common().split_whitespace();
            common.any(|w| w == word)
        };
        let own: Vec<bool> = words.iter().map(|w| has(self, w)).collect();
        let others = Language::ALL.into_iter().filter(|&other| other != self);
        others.into_iter().any(|other| {
            // Só conta o que existe no outro idioma e não neste.
            let theirs: Vec<bool> = words
                .iter()
                .zip(&own)
                .map(|(w, own)| !own && has(other, w))
                .collect();
            let count = |hits: &[bool]| hits.iter().filter(|&&hit| hit).count();
            let needed = if words.len() < WINDOW { 2 } else { 3 };
            let size = WINDOW.min(words.len()).max(1);
            theirs
                .windows(size)
                .zip(own.windows(size))
                .any(|(theirs, own)| count(theirs) >= needed && count(theirs) > count(own))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Language::{English, Portuguese, Spanish};

    #[test]
    fn notices_a_change_of_language() {
        for drifted in [
            "The soldier, when employed in operations of guarantee that has a time for.",
            "Não tem diferença. The policier military has an emprego for a day today.",
            "O policial militar who is acquartelado, o nosso soldado is quartelado.",
            "So that is it.",
        ] {
            assert!(Portuguese.is_foreign(drifted), "{drifted}");
        }
        assert!(English.is_foreign("Ele tem um emprego para a vida toda, não é?"));
        assert!(
            Portuguese
                .is_foreign("El policial y los soldados no son muy diferentes, pero hay más.")
        );
        assert!(!Spanish.is_foreign("El policía tiene un empleo para toda la vida."));
    }

    #[test]
    fn loose_terms_are_not_another_language() {
        for normal in [
            "",
            "Sim.",
            "Faz o deploy do backend e depois manda o link do pull request no Slack.",
            "Ele é CEO da startup, o feedback do meeting foi on point.",
            "Eu assisti The Last of Us ontem com a minha irmã.",
            "Não tem diferença, tem diferença de regime e de destinação.",
            "Ele não me disse se ia ou se não ia, mas até aí tudo bem.",
        ] {
            assert!(!Portuguese.is_foreign(normal), "{normal}");
        }
        assert!(
            !English.is_foreign("The police officer has a job for life, and that is a big deal.")
        );
    }
}
