//! Diagramas elétricos a partir de planilhas.
//!
//! O caminho é sempre o mesmo: `source` lê, `panel` interpreta, `calc` calcula, `single_line` e
//! `starter` montam a lista de ligações e a desenham, e `report` junta tudo em folhas. O desenho
//! nunca é a fonte de um dado.

pub mod calc;
pub mod dxf;
pub mod export;
pub mod netlist;
pub mod panel;
pub mod report;
pub mod sheet;
pub mod single_line;
pub mod source;
mod star_delta;
pub mod starter;
mod symbols;
pub mod units;
