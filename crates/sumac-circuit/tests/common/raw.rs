/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reads the binary raw files that ngspice writes.

/// One analysis: a table with a named column for each saved quantity.
pub struct Plot {
    pub name: String,
    pub columns: Vec<String>,
    complex: bool,
    data: Vec<f64>,
}

impl Plot {
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.data.len() / self.width()
    }
    fn width(&self) -> usize {
        self.columns.len() * if self.complex { 2 } else { 1 }
    }
    fn position(&self, column: &str) -> usize {
        let found = self.columns.iter().position(|c| c == column);
        found.unwrap_or_else(|| panic!("no column '{column}' among {:?}", self.columns))
    }
    pub fn real(&self, column: &str) -> Vec<f64> {
        let k = self.position(column) * self.width() / self.columns.len();
        self.data.chunks_exact(self.width()).map(|row| row[k]).collect()
    }
    /// Imaginary part of a column of an AC analysis.
    #[allow(dead_code)]
    pub fn imaginary(&self, column: &str) -> Vec<f64> {
        assert!(self.complex, "'{}' has no imaginary parts", self.name);
        let k = 2 * self.position(column) + 1;
        self.data.chunks_exact(self.width()).map(|row| row[k]).collect()
    }
}

/// All analyses in a file, in order.
pub fn read(mut bytes: &[u8]) -> Vec<Plot> {
    let mut plots = Vec::new();
    while !bytes.is_empty() {
        let marker = b"Binary:\n";
        let end = bytes.windows(marker.len()).position(|w| w == marker).expect("not a binary raw file");
        let header = String::from_utf8_lossy(&bytes[..end]).into_owned();
        bytes = &bytes[end + marker.len()..];
        let field = |name: &str| {
            let line = header.lines().find_map(|l| l.strip_prefix(name));
            line.unwrap_or_else(|| panic!("no '{name}' in raw file")).trim().to_string()
        };
        let count = |name: &str| field(name).parse::<usize>().unwrap();
        let complex = field("Flags:").contains("complex");
        let list = header.lines().skip_while(|l| !l.starts_with("Variables:")).skip(1);
        let columns: Vec<String> = list.map(|l| l.split_whitespace().nth(1).unwrap().to_string()).collect();
        assert_eq!(columns.len(), count("No. Variables:"));
        let n = columns.len() * count("No. Points:") * if complex { 2 } else { 1 };
        let data = bytes[..8 * n].as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect();
        bytes = &bytes[8 * n..];
        plots.push(Plot { name: field("Plotname:"), columns, complex, data });
    }
    plots
}
