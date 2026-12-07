//! Reads the agent's output a line at a time without letting one huge line fill the memory.

use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// One line of output.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Text(String),
    /// A line longer than the limit; its content was dropped as it came.
    TooLong,
}

/// Lines of `reader`, each at most `max` bytes.
pub struct LineReader<R> {
    reader: R,
    max: usize,
}

impl<R: AsyncBufRead + Unpin> LineReader<R> {
    pub fn new(reader: R, max: usize) -> Self {
        Self { reader, max }
    }

    /// The next line without its line ending; None at the end of the stream.
    pub async fn next_line(&mut self) -> std::io::Result<Option<Line>> {
        let mut line = Vec::new();
        let mut too_long = false;
        let mut seen_any = false;

        loop {
            let chunk = self.reader.fill_buf().await?;

            if chunk.is_empty() {
                return Ok(seen_any.then(|| finish(line, too_long)));
            }

            seen_any = true;

            let newline = chunk.iter().position(|byte| *byte == b'\n');
            let content = &chunk[..newline.unwrap_or(chunk.len())];

            if !too_long {
                if line.len() + content.len() > self.max {
                    too_long = true;
                    line = Vec::new();
                } else {
                    line.extend_from_slice(content);
                }
            }

            let used = newline.map_or(chunk.len(), |at| at + 1);
            self.reader.consume(used);

            if newline.is_some() {
                return Ok(Some(finish(line, too_long)));
            }
        }
    }
}

fn finish(mut line: Vec<u8>, too_long: bool) -> Line {
    if too_long {
        return Line::TooLong;
    }

    if line.last() == Some(&b'\r') {
        line.pop();
    }

    Line::Text(String::from_utf8_lossy(&line).into_owned())
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    async fn lines(input: &[u8], max: usize) -> Vec<Line> {
        let mut reader = LineReader::new(BufReader::with_capacity(4, input), max);
        let mut lines = Vec::new();

        while let Some(line) = reader.next_line().await.unwrap() {
            lines.push(line);
        }

        lines
    }

    #[tokio::test]
    async fn splits_lines_across_small_reads() {
        let got = lines(b"one\r\ntwo\n\nlast", 100).await;

        assert_eq!(
            got,
            [
                Line::Text("one".into()),
                Line::Text("two".into()),
                Line::Text(String::new()),
                Line::Text("last".into())
            ]
        );
    }

    #[tokio::test]
    async fn a_line_over_the_limit_is_skipped_and_the_next_one_is_read() {
        let mut input = vec![b'x'; 50];
        input.extend_from_slice(b"\nok\n");

        let got = lines(&input, 10).await;

        assert_eq!(got, [Line::TooLong, Line::Text("ok".into())]);
    }

    #[tokio::test]
    async fn a_line_of_exactly_the_limit_is_kept() {
        let got = lines(b"abcde\n", 5).await;

        assert_eq!(got, [Line::Text("abcde".into())]);
    }
}
