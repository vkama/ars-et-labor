//! AAC dentro de um MP4 (.m4a), que toca em qualquer aparelho e já sabe a própria duração.

use crate::player::AacFile;
use std::ops::Range;

/// Amostras em cada quadro do AAC-LC.
const FRAME: usize = 1024;

/// Põe o áudio de `aac` em um M4A. Só as amostras de `heard` tocam: as de antes são o atraso do
/// codificador, e as de depois, a sobra do último quadro.
pub(crate) fn wrap(aac: &AacFile, heard: Range<usize>) -> Vec<u8> {
    let frames: Vec<&[u8]> = aac.frames().take(heard.end.div_ceil(FRAME)).collect();
    let audio = frames.concat();
    let kind = boxed(b"ftyp", &[b"M4A ", &be(0), b"M4A ", b"mp42", b"isom"]);
    // O índice diz onde o áudio começa, que depende do tamanho do próprio índice.
    let size = index(aac, &frames, &heard, 0).len();
    let start = kind.len() + size + 8;
    let index = index(aac, &frames, &heard, start);
    [kind, index, boxed(b"mdat", &[&audio])].concat()
}

fn be(number: usize) -> [u8; 4] {
    (number as u32).to_be_bytes()
}

fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    [&be(content.len() + 8), &name[..], &content].concat()
}

/// Tudo sobre o áudio: duração, formato e onde está cada quadro.
fn index(aac: &AacFile, frames: &[&[u8]], heard: &Range<usize>, start: usize) -> Vec<u8> {
    let rate = be(aac.rate() as usize);
    let zero = be(0);
    let one = be(1);
    let length = be(heard.len());
    let total = be(frames.len() * FRAME);
    let bytes: usize = frames.iter().map(|f| f.len()).sum();
    let largest = frames.iter().map(|f| f.len()).max().unwrap_or(0);
    let bits = bytes * 8 * aac.rate() as usize / (frames.len() * FRAME).max(1);

    let fixed_one = be(0x1_0000);
    let matrix = [
        fixed_one,
        zero,
        zero,
        zero,
        fixed_one,
        zero,
        zero,
        zero,
        be(0x4000_0000),
    ]
    .concat();
    let volume = [1, 0, 0, 0];
    let movie = boxed(
        b"mvhd",
        &[
            &[0; 12],
            &rate,
            &length,
            &fixed_one,
            &volume,
            &[0; 8],
            &matrix,
            &[0; 24],
            &be(2),
        ],
    );
    let track = boxed(
        b"tkhd",
        &[
            &be(7),
            &[0; 8],
            &one,
            &zero,
            &length,
            &[0; 12],
            &volume,
            &matrix,
            &[0; 8],
        ],
    );
    let edit = boxed(
        b"elst",
        &[&zero, &one, &length, &be(heard.start), &fixed_one],
    );

    let config = aac.config();
    let decoder = [
        // AAC, áudio, folga de um quadro, taxas máxima e média.
        &[0x04, 13 + 2 + config.len() as u8, 0x40, 0x15][..],
        &be(largest)[1..],
        &be(bits),
        &be(bits),
        &[0x05, config.len() as u8],
        &config,
    ]
    .concat();
    let stream = [
        &[0x03, (3 + decoder.len() + 3) as u8, 0, 0, 0][..],
        &decoder,
        &[0x06, 1, 2],
    ]
    .concat();
    let format = boxed(
        b"mp4a",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 8],
            &[0, 1, 0, 16, 0, 0, 0, 0],
            // 16.16, com a taxa na parte inteira. Taxas maiores valem as de `config`.
            &be((aac.rate().min(65_535) as usize) << 16),
            &boxed(b"esds", &[&zero, &stream]),
        ],
    );
    let sizes: Vec<u8> = frames.iter().flat_map(|f| be(f.len())).collect();
    let count = be(frames.len());
    let table = boxed(
        b"stbl",
        &[
            &boxed(b"stsd", &[&zero, &one, &format]),
            &boxed(b"stts", &[&zero, &one, &count, &be(FRAME)]),
            &boxed(b"stsc", &[&zero, &one, &one, &count, &one]),
            &boxed(b"stsz", &[&zero, &zero, &count, &sizes]),
            &boxed(b"stco", &[&zero, &one, &be(start)]),
        ],
    );
    let source = boxed(b"dref", &[&zero, &one, &boxed(b"url ", &[&one])]);
    let media = boxed(
        b"minf",
        &[
            &boxed(b"smhd", &[&[0; 8]]),
            &boxed(b"dinf", &[&source]),
            &table,
        ],
    );
    // Idioma: "und", indefinido.
    let header = boxed(b"mdhd", &[&[0; 12], &rate, &total, &[0x55, 0xC4, 0, 0]]);
    let handler = boxed(b"hdlr", &[&[0; 8], b"soun", &[0; 12], &[0]]);
    let media = boxed(b"mdia", &[&header, &handler, &media]);
    let track = boxed(b"trak", &[&track, &boxed(b"edts", &[&edit]), &media]);
    boxed(b"moov", &[&movie, &track])
}
