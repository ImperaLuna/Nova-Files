use std::io::{self, Read, Write};

const STEP: u64 = 0x10_0000;
const MORE: &str = "+";
const WHOLE: u64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unheard;

impl From<Unheard> for io::Error {
    fn from(Unheard: Unheard) -> Self {
        io::ErrorKind::BrokenPipe.into()
    }
}

pub struct Told<'a, W> {
    out: &'a mut W,
    untold: u64,
}

impl<'a, W: Write> Told<'a, W> {
    pub const fn new(out: &'a mut W) -> Self {
        Self { out, untold: 0 }
    }

    pub fn bytes(&mut self, bytes: u64) -> Result<(), Unheard> {
        self.untold += bytes;
        if self.untold < STEP {
            return Ok(());
        }
        self.say(MORE)
    }

    pub fn item(&mut self) -> Result<(), Unheard> {
        self.say("")
    }

    pub const fn reading<R>(&mut self, from: R) -> Reading<'_, 'a, R, W> {
        Reading { from, told: self }
    }

    fn say(&mut self, lead: &str) -> Result<(), Unheard> {
        let bytes = std::mem::take(&mut self.untold);
        writeln!(self.out, "{lead}{bytes}")
            .and_then(|()| self.out.flush())
            .map_err(|_| Unheard)
    }
}

pub struct Reading<'t, 'a, R, W> {
    from: R,
    told: &'t mut Told<'a, W>,
}

impl<R: Read, W: Write> Read for Reading<'_, '_, R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(buffer)?;
        self.told.bytes(read as u64)?;
        Ok(read)
    }
}

pub struct Writing<'t, 'a, T, W> {
    to: T,
    told: &'t mut Told<'a, W>,
    left: u64,
}

impl<'t, 'a, T, W: Write> Writing<'t, 'a, T, W> {
    pub const fn new(to: T, told: &'t mut Told<'a, W>) -> Self {
        Self { to, told, left: 0 }
    }

    pub const fn starts(&mut self, size: u64) {
        self.left = size;
    }

    pub fn ends(&mut self) -> Result<(), Unheard> {
        self.told.bytes(std::mem::take(&mut self.left))?;
        self.told.item()
    }

    pub fn into_inner(self) -> T {
        self.to
    }
}

impl<T: Write, W: Write> Write for Writing<'_, '_, T, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.to.write(buffer)?;
        let counted = self.left.min(written as u64);
        self.left -= counted;
        self.told.bytes(counted)?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

pub struct Share<'a, W> {
    told: Told<'a, W>,
    total: u64,
    counted: u64,
}

impl<'a, W: Write> Share<'a, W> {
    pub const fn of(total: u64, told: Told<'a, W>) -> Self {
        Self {
            told,
            total,
            counted: 0,
        }
    }

    pub fn percent(&mut self, percent: u64) -> Result<(), Unheard> {
        let reached = self.total / WHOLE * percent.min(WHOLE);
        self.reach(reached)
    }

    pub fn item(&mut self) -> Result<(), Unheard> {
        self.told.item()
    }

    pub fn whole(&mut self) -> Result<(), Unheard> {
        self.reach(self.total)
    }

    fn reach(&mut self, reached: u64) -> Result<(), Unheard> {
        let more = reached.saturating_sub(self.counted);
        if more == 0 {
            return Ok(());
        }
        self.counted += more;
        self.told.untold += more;
        self.told.say(MORE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(tell: impl FnOnce(&mut Told<'_, Vec<u8>>)) -> String {
        let mut out = Vec::new();
        tell(&mut Told::new(&mut out));
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn bytes_are_told_a_step_at_a_time_and_the_rest_with_the_item() {
        let said = said(|told| {
            told.bytes(STEP - 1).unwrap();
            told.bytes(3).unwrap();
            told.bytes(4).unwrap();
            told.item().unwrap();
            told.item().unwrap();
        });
        assert_eq!(said, format!("+{}\n4\n0\n", STEP + 2));
    }

    #[test]
    fn a_written_file_counts_its_size_whatever_goes_around_it() {
        let said = said(|told| {
            let mut writing = Writing::new(Vec::new(), told);
            writing.write_all(b"header").unwrap();
            writing.starts(3);
            writing.write_all(b"abc and padding").unwrap();
            writing.ends().unwrap();
            writing.starts(9);
            writing.write_all(b"holes").unwrap();
            writing.ends().unwrap();
        });
        assert_eq!(said, "3\n9\n");
    }

    #[test]
    fn a_share_only_grows_and_ends_whole() {
        let mut out = Vec::new();
        let mut share = Share::of(250, Told::new(&mut out));
        share.percent(0).unwrap();
        share.item().unwrap();
        share.percent(50).unwrap();
        share.percent(40).unwrap();
        share.percent(900).unwrap();
        share.whole().unwrap();
        share.whole().unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "0\n+100\n+100\n+50\n");
    }
}
