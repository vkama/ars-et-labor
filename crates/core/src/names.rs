//! Nome de cada pessoa, pelo que é dito: quem se apresenta, e quem é chamado e responde.
//!
//! Um nome errado é pior que "Pessoa 1", então um indício só vale se nada o contradisser. O tom da
//! voz confirma ou descarta um nome, mas nunca basta para dar um. As regras são do português.

use crate::people::Gender;
use std::collections::HashMap;

const MALE: &str = "abel abner adao adauto ademar ademir adilson adriano afonso agnaldo airton alan \
    alberto aldo alessandro alex alexandre alfredo almir aloisio alvaro amadeu amauri amilton \
    anderson andre angelo antonio aquiles ari ariel arlindo armando arnaldo arthur artur augusto \
    aurelio benedito benjamin bento bernardo beto breno bruno bryan caetano caio camilo carlinhos \
    carlos cassio cadu celio celso cesar charles chico cicero claudinei claudio cleber cleiton \
    cristiano cristovao daniel danilo dario davi david denis diego diogo dirceu domingos douglas \
    edgar edilson edinho edmilson edmundo edson eduardo elias elton emanuel emerson enrico enzo \
    erick eric ernesto estevao eugenio evandro everton ezequiel fabiano fabio fabricio felipe \
    fernando filipe flavio francisco frederico fred gabriel genaro george geraldo gerson gilberto \
    gilmar gilson giovani giovanni guilherme gustavo guto heitor helio henrique hugo humberto \
    iago igor ismael israel italo ivan ivo jacob jair jairo jaime jean jefferson jeferson \
    jeremias jesse joao joaquim joel jonas jonatas jonathan jorge jose josue juca juliano julio \
    junior juninho kaique kaua kauan kevin laercio lauro lazaro leandro leo leonardo leonel \
    leopoldo levi lincoln lorenzo lourenco luan lucas luciano lucio luis luiz luisinho maicon \
    manoel manuel marcelo marcio marco marcos mario mateus matheus matias mauricio mauro max \
    miguel milton moacir moises murilo natan nathan nelson nestor neto newton nicolas nicolau \
    nilson nilton norberto odair olavo orlando oscar osmar osvaldo oswaldo otavio pablo patrick \
    paulinho paulo pedrinho pedro pietro rafael raimundo ramon raul reginaldo reinaldo renan \
    renato ricardo roberto robson rodolfo rodrigo rogerio romulo ronaldo roni ruan rubens rui \
    samuel sandro saulo sebastiao sergio serginho severino sidnei silas silvio simao tadeu \
    thales tales theo thiago tiago tito tobias tomas ulisses vagner valdir valmir valter vander \
    vanderlei vicente victor vinicius vini vitor wagner waldir walter wanderson washington wellington \
    wesley william willian wilson yago yuri zeca ze";

const FEMALE: &str = "adelaide adelia adriana agata agatha alana alessandra alexandra alice aline \
    alma amanda amelia ana anabela andrea andreia andressa angela angelica anita antonia aparecida \
    ariana ariane aurora barbara beatriz bela berenice bernadete betina bia bianca brenda bruna \
    camila carina carla carlota carmem carmen carol carolina caroline cassia catarina cecilia \
    celeste celia celina cida cintia clara clarice clarissa claudia cleide cleusa cris cristiana \
    cristiane cristina daiane daniela daniele danielle debora denise diana dilma dirce dora \
    doroteia dulce edna elaine eliana eliane elis elisa elisabete elisangela eliza elizabeth elza \
    emanuela emilia emily erica erika ester eugenia eva evelyn fabiana fabiola fatima fernanda \
    flavia flora francisca gabi gabriela gabriele geovana gigi giovana giovanna gisele giselle \
    gleice gloria graca graziela heloisa helena helo hilda iara ines ingrid iolanda irene iris \
    isa isabel isabela isabella isabelle isadora ivana ivete ivone izabel jacqueline jade janaina \
    jandira jaqueline jessica joana joelma josefa josiane joyce julia juliana julieta jussara \
    karen karina karine katia kelly lais lara larissa laura leila leticia lia lidia ligia lilian \
    liliane livia lorena lourdes lu luana lucia luciana luciene luiza luisa luna madalena maiara \
    maira maisa malu manuela mara marcela marcia margarida margarete maria mariana mariane marilda \
    marilia marina marisa maristela marlene marli marta martha mayara melissa mercedes mel michele \
    michelle milena mirela miriam monica monique nadia nair natalia natasha nathalia neide neusa \
    nicole nina nilza norma olga olivia pamela patricia paula paulina pietra poliana priscila \
    rafaela raissa raquel rebeca regina renata rita roberta rosa rosana rosangela rose roseli \
    rosemary rosimeire rute ruth sabrina samanta samantha samara sandra sara sarah selma sheila \
    silvana silvia simone sofia solange sonia sophia soraia stefany stella sueli susana suzana \
    tainara talita tania tatiana tati teresa tereza thais tais thalita valentina valeria vanda \
    vanessa vera veronica vilma viviane vitoria vivian yara yasmin zelia zilda";

/// Servem para homens e mulheres.
const EITHER: &str = "dani darci duda fe gabs jo juci lucimar nana rafa sam val";

/// Antes do nome, sem vírgula, ainda é um chamado: "oi João", "valeu, Dr. Paulo".
const CALLS: &str = "ô oi olá ei opa fala aí obrigado obrigada valeu brigado brigada tchau desculpa \
    desculpe dia tarde noite seu dona doutor doutora dr dra professor professora né viu escuta olha";

/// Quem agradece ou concorda costuma se dirigir a quem acabou de falar.
const ANSWERS: &str = "obrigado obrigada valeu brigado brigada concordo exato exatamente verdade isso \
    certo perfeito beleza boa entendi claro";

/// "Meu irmão, João, foi": o nome explica a palavra anterior, não chama ninguém.
const RELATIVES: &str = "irmão irmã amigo amiga filho filha marido esposa esposo mulher namorado \
    namorada chefe colega primo prima tio tia pai mãe avô avó vizinho vizinha sócio sócia cliente \
    médico médica advogado advogada presidente ministro ministra";

const INTRODUCTIONS: [&[&str]; 9] = [
    &["meu", "nome", "é"],
    &["me", "chamo"],
    &["aqui", "é", "o"],
    &["aqui", "é", "a"],
    &["quem", "fala", "é", "o"],
    &["quem", "fala", "é", "a"],
    &["eu", "sou", "o"],
    &["eu", "sou", "a"],
    &["pode", "me", "chamar", "de"],
];

const INTRODUCED: i32 = 6;
const CALLED: i32 = 2;
const TONE_AGREES: i32 = 1;
const TONE_DISAGREES: i32 = -4;
/// Ninguém costuma chamar a si mesmo.
const CALLS_THIS_NAME: i32 = -3;
const MENTIONS_THIS_NAME: i32 = -1;
/// Um chamado respondido por uma voz que combina com o nome já basta; sem saber o tom, são dois.
const ENOUGH: i32 = 3;
/// Vantagem exigida sobre a segunda opção.
const MARGIN: i32 = 2;
/// Quem foi chamado há mais palavras que isso pode não ser quem respondeu.
const NEAR_THE_END: usize = 25;

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Minúsculas e sem acentos, para "Joao" e "João" serem o mesmo nome.
fn key(word: &str) -> String {
    let plain = |c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'ê' | 'è' | 'ë' => 'e',
        'í' | 'î' | 'ï' => 'i',
        'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    };
    word.to_lowercase().chars().map(plain).collect()
}

fn is_name(word: &str) -> bool {
    let key = key(word);
    [MALE, FEMALE, EITHER].iter().any(|list| listed(list, &key))
}

/// Verdadeiro para a marcação de uma fala: "Pessoa 1" ou um nome conhecido.
pub(crate) fn is_label(text: &str) -> bool {
    let person = text.strip_prefix("Pessoa ");
    person.is_some_and(|n| n.parse::<u32>().is_ok())
        || (!text.is_empty() && text.split(' ').all(|w| is_capitalized(w) && is_name(w)))
}

/// Gênero mais comum de um nome; o primeiro decide em "Maria José" ou "João Maria".
fn gender_of(name: &str) -> Option<Gender> {
    let first = key(name.split(' ').next()?);
    if listed(MALE, &first) {
        Some(Gender::Male)
    } else if listed(FEMALE, &first) {
        Some(Gender::Female)
    } else {
        None
    }
}

fn is_capitalized(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

struct Token<'a> {
    word: &'a str,
    lower: String,
    /// Pontuação logo depois da palavra.
    after: bool,
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    text.split_whitespace()
        .filter_map(|raw| {
            let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
            let end = raw.trim_end_matches(['"', '”', ')']);
            (!word.is_empty()).then(|| Token {
                word,
                lower: word.to_lowercase(),
                after: end.ends_with([',', '.', '?', '!', '…', ';', ':']),
            })
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum Use {
    Introduction,
    Call,
    Mention,
}

/// Nomes em `tokens`: posição, nome completo e como foi usado.
fn uses(tokens: &[Token]) -> Vec<(usize, String, Use)> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let start = i;
        i += 1;
        if !is_capitalized(tokens[start].word) {
            continue;
        }
        let before = |n: usize| start.checked_sub(n).map(|at| &tokens[at]);
        let introduced = INTRODUCTIONS.iter().any(|phrase| {
            start >= phrase.len()
                && phrase
                    .iter()
                    .zip(&tokens[start - phrase.len()..start])
                    .all(|(p, t)| *p == t.lower)
        });
        // Numa apresentação, vale até um nome fora da lista.
        if !introduced && !is_name(tokens[start].word) {
            continue;
        }
        let mut name = tokens[start].word.to_owned();
        while i < tokens.len()
            && !tokens[i - 1].after
            && is_capitalized(tokens[i].word)
            && is_name(tokens[i].word)
        {
            name = format!("{name} {}", tokens[i].word);
            i += 1;
        }
        if introduced {
            found.push((start, name, Use::Introduction));
            continue;
        }
        let closed = tokens[i - 1].after || i == tokens.len();
        let opened = before(1).is_none_or(|t| t.after || listed(CALLS, &t.lower));
        // "Ô João, ..." costuma ser transcrito como "O João, ...".
        let hailed = tokens[i - 1].after
            && before(1).is_some_and(|t| ["o", "ô", "ó"].contains(&&*t.lower))
            && before(2).is_none_or(|t| t.after);
        // "Maria, João e Pedro" é uma lista, não um chamado.
        let near = |at: Option<usize>| {
            at.and_then(|at| tokens.get(at))
                .is_some_and(|t| is_capitalized(t.word) && is_name(t.word))
        };
        let in_list = near(start.checked_sub(1))
            || near(
                start
                    .checked_sub(2)
                    .filter(|&at| tokens[at + 1].lower == "e"),
            )
            || near(Some(i))
            || (tokens.get(i).is_some_and(|t| t.lower == "e") && near(Some(i + 1)));
        let explains = before(1).is_some_and(|t| listed(RELATIVES, &t.lower));
        let call = closed && (opened || hailed) && !in_list && !explains;
        found.push((start, name, if call { Use::Call } else { Use::Mention }));
    }
    found
}

/// Nome de cada pessoa, quando os indícios bastam. `said` são as falas em ordem, com quem disse
/// cada uma, e `genders`, o que o tom de cada voz indica.
pub fn identify(said: &[(usize, &str)], genders: &[Option<Gender>]) -> Vec<Option<String>> {
    let people = genders.len();
    let mut names: Vec<(String, String)> = Vec::new(); // chave e como foi escrito
    let mut scores: HashMap<(usize, usize), i32> = HashMap::new(); // (pessoa, nome)
    let mut introduced: Vec<(usize, usize)> = Vec::new();
    for (at, &(speaker, text)) in said.iter().enumerate() {
        let tokens = tokens(text);
        let neighbor = |at: Option<usize>| {
            let person = said.get(at?)?.0;
            (person != speaker).then_some(person)
        };
        for (position, name, how) in uses(&tokens) {
            let key = key(&name);
            let id = names
                .iter()
                .position(|(k, _)| *k == key)
                .unwrap_or_else(|| {
                    names.push((key, name));
                    names.len() - 1
                });
            let mut add = |person: usize, points: i32| {
                *scores.entry((person, id)).or_default() += points;
            };
            match how {
                Use::Introduction => {
                    add(speaker, INTRODUCED);
                    introduced.push((speaker, id));
                }
                Use::Mention => add(speaker, MENTIONS_THIS_NAME),
                Use::Call => {
                    add(speaker, CALLS_THIS_NAME);
                    let answering = tokens[..position]
                        .iter()
                        .rev()
                        .take(3)
                        .any(|t| listed(ANSWERS, &t.lower));
                    let called = if people == 2 {
                        Some(1 - speaker)
                    } else if answering && position <= 6 {
                        neighbor(at.checked_sub(1))
                    } else if tokens.len() - position <= NEAR_THE_END {
                        neighbor(Some(at + 1))
                    } else {
                        None
                    };
                    if let Some(person) = called {
                        add(person, CALLED);
                    }
                }
            }
        }
    }
    for (&(person, id), score) in &mut scores {
        let agrees = gender_of(&names[id].1)
            .zip(genders[person])
            .map(|(name, voice)| name == voice);
        *score += match agrees {
            // Quem diz o próprio nome sabe mais que o tom da voz.
            Some(false) if !introduced.contains(&(person, id)) => TONE_DISAGREES,
            Some(true) if *score > 0 => TONE_AGREES,
            _ => 0,
        };
    }

    let score = |person: usize, id: usize| scores.get(&(person, id)).copied().unwrap_or(0);
    let mut result = vec![None; people];
    for (person, slot) in result.iter_mut().enumerate() {
        let Some(id) = (0..names.len()).max_by_key(|&id| score(person, id)) else {
            continue;
        };
        let own = score(person, id);
        let others = (0..people)
            .filter(|&p| p != person)
            .map(|p| score(p, id))
            .chain(
                (0..names.len())
                    .filter(|&n| n != id)
                    .map(|n| score(person, n)),
            )
            .max()
            .unwrap_or(0);
        if own >= ENOUGH && own - others.max(0) >= MARGIN {
            *slot = Some(names[id].1.clone());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use Gender::{Female, Male};

    fn named(said: &[(usize, &str)], genders: &[Option<Gender>]) -> Vec<String> {
        let names = identify(said, genders).into_iter();
        names.map(Option::unwrap_or_default).collect()
    }

    #[test]
    fn who_is_called_and_answers_gets_the_name() {
        let said = [
            (0, "Vamos começar. João, você terminou o relatório?"),
            (1, "Terminei ontem."),
            (2, "Eu ainda não."),
        ];
        let voices = [Some(Female), Some(Male), Some(Female)];
        assert_eq!(named(&said, &voices), ["", "João", ""]);
        // Sem saber o tom, um chamado só não basta.
        assert_eq!(named(&said, &[None, None, None]), ["", "", ""]);
        // A voz não combina: quem respondeu foi outra pessoa.
        assert_eq!(named(&said, &[None, Some(Female), None]), ["", "", ""]);
        // "Ô João" transcrito como "O João".
        let hail = [(0, "O João, vem cá."), (1, "Já vou."), (2, "Oi.")];
        assert_eq!(named(&hail, &voices), ["", "João", ""]);
    }

    #[test]
    fn repeated_calls_are_enough_without_the_tone() {
        let said = [
            (0, "Tudo bem, Mariana?"),
            (1, "Tudo."),
            (2, "Mariana, e o prazo?"),
            (1, "Sexta."),
            (0, "Obrigado, Mariana."),
        ];
        assert_eq!(named(&said, &[None, None, None]), ["", "Mariana", ""]);
    }

    #[test]
    fn introductions_win() {
        let said = [
            (0, "Oi, meu nome é Joao Pedro e eu cuido das vendas."),
            (1, "Aqui é a Kethelyn, do suporte."),
        ];
        let voices = [Some(Female), None];
        assert_eq!(named(&said, &voices), ["Joao Pedro", "Kethelyn"]);
    }

    #[test]
    fn thanks_go_to_who_just_spoke() {
        let said = [
            (1, "O prazo é sexta."),
            (0, "Obrigada, Carlos. Vamos ao próximo assunto."),
            (2, "Posso começar?"),
        ];
        let voices = [Some(Female), Some(Male), Some(Male)];
        assert_eq!(named(&said, &voices), ["", "Carlos", ""]);
    }

    #[test]
    fn talking_about_someone_is_not_calling() {
        for text in [
            "O João falou que não vem.",
            "Vieram Maria, João, Pedro e Ana.",
            "Meu irmão, João, mora longe.",
            "Falei com o João.",
        ] {
            let kinds = uses(&tokens(text));
            assert!(!kinds.is_empty(), "{text}");
            assert!(kinds.iter().all(|(_, _, k)| *k == Use::Mention), "{text}");
        }
        assert!(uses(&tokens("Tudo bem, pessoal? Brasil, vamos.")).is_empty());
    }

    #[test]
    fn labels_are_recognized() {
        for label in ["Pessoa 2", "João", "Ana Paula"] {
            assert!(is_label(label), "{label}");
        }
        for text in ["", "Pessoa física", "Nota", "Comprar", "maria"] {
            assert!(!is_label(text), "{text}");
        }
    }
}
