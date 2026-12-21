use std::borrow::Cow;
use std::io::{self, Write};

use anyhow::{Context, Result, anyhow};

use crate::cmd::{Query, Run};
use crate::config;
use crate::db::{self, Database, Dir, Epoch, Rank, StreamOptions};
use crate::error::{BrokenPipeHandler, SilentExit};
use crate::fs_search::{self, SearchOptions};
use crate::util::{self, Fzf, FzfChild};

impl Run for Query {
    fn run(&self) -> Result<()> {
        db::with(|db| self.query(db))
    }
}

impl Query {
    fn query(&self, db: &mut Database<'_>) -> Result<()> {
        let now = util::current_time()?;
        let halflife = config::halflife()?;

        let mut options = StreamOptions::new(now)
            .with_halflife(halflife)
            .with_keywords(self.keywords.iter().map(|s| s.as_str()))
            .with_base_dir(self.base_dir.clone());
        if !self.all {
            options = options.with_exists(true).with_resolve_symlinks(config::resolve_symlinks());
        }
        if self.list {
            let stream = db::stream(db, options);
            return self.query_list(stream, now, halflife);
        }

        let dirs: Vec<Dir<'_>> = db::stream(db, options).collect();
        let had_any = !dirs.is_empty();
        let matched: Vec<Dir<'_>> = dirs
            .into_iter()
            .filter(|dir| Some(dir.path.as_ref()) != self.exclude.as_deref())
            .collect();
        if matched.is_empty() {
            if had_any {
                return if self.interactive {
                    Err(anyhow!("no match found"))
                } else {
                    Err(anyhow!("you are already in the only match"))
                };
            }
            return self.query_fallback(now, halflife);
        }
        if self.interactive {
            return self.query_interactive(matched, now, halflife);
        }
        self.query_first(&matched[0], now, halflife)
    }

    fn query_interactive<'a>(&self, dirs: Vec<Dir<'a>>, now: Epoch, halflife: Rank) -> Result<()> {
        let mut fzf = Self::get_fzf()?;
        let mut selection = None;
        for dir in dirs {
            if let Some(found) = fzf.write(&dir, now, halflife)? {
                selection = Some(found);
                break;
            }
        }
        let selection = match selection {
            Some(selection) => selection,
            None => fzf.wait()?,
        };

        let stdout = &mut io::stdout();
        if self.score {
            write!(stdout, "{selection}").pipe_exit("stdout")?;
        } else {
            let path = selection.get(7..).context("could not read selection from fzf")?;
            write!(stdout, "{path}").pipe_exit("stdout")?;
        }
        stdout.flush().pipe_exit("stdout")
    }

    fn query_list<'a>(
        &self,
        stream: impl Iterator<Item = Dir<'a>>,
        now: Epoch,
        halflife: Rank,
    ) -> Result<()> {
        let handle = &mut io::stdout().lock();
        for dir in stream.filter(|dir| Some(dir.path.as_ref()) != self.exclude.as_deref()) {
            let dir =
                if self.score { dir.display().with_score(now, halflife) } else { dir.display() };
            writeln!(handle, "{dir}").pipe_exit("stdout")?;
        }
        Ok(())
    }

    fn query_first(&self, dir: &Dir<'_>, now: Epoch, halflife: Rank) -> Result<()> {
        let handle = &mut io::stdout();
        let dir = if self.score { dir.display().with_score(now, halflife) } else { dir.display() };
        writeln!(handle, "{dir}").pipe_exit("stdout")
    }

    fn query_fallback(&self, now: Epoch, halflife: Rank) -> Result<()> {
        if !config::fallback_enabled() {
            return Err(anyhow!("no match found"));
        }
        let exclude_dirs = config::exclude_dirs()?;
        let depth = config::fallback_depth()?;
        let candidates = fs_search::find(SearchOptions {
            keywords: &self.keywords,
            base_dir: self.base_dir.as_deref(),
            exclude: self.exclude.as_deref(),
            exclude_dirs: &exclude_dirs,
            depth: Some(depth),
        })?;
        match candidates.len() {
            0 => Err(anyhow!("no match found")),
            1 => self.write_fallback_path(&candidates[0]),
            _ => match self.pick_fallback(&candidates, now, halflife) {
                Ok(selection) => self.write_fallback_selection(&selection),
                Err(err) => {
                    if err.downcast_ref::<SilentExit>().is_none() {
                        for candidate in &candidates {
                            eprintln!("{candidate}");
                        }
                    }
                    Err(err)
                }
            },
        }
    }

    fn write_fallback_path(&self, path: &str) -> Result<()> {
        let handle = &mut io::stdout();
        writeln!(handle, "{path}").pipe_exit("stdout")
    }

    fn write_fallback_selection(&self, selection: &str) -> Result<()> {
        let stdout = &mut io::stdout();
        let path = selection.get(7..).context("could not read selection from fzf")?;
        write!(stdout, "{path}").pipe_exit("stdout")?;
        stdout.flush().pipe_exit("stdout")
    }

    fn pick_fallback(&self, candidates: &[String], now: Epoch, halflife: Rank) -> Result<String> {
        let mut fzf = Self::get_fzf()?;
        for candidate in candidates {
            let dir =
                Dir { path: Cow::Borrowed(candidate.as_str()), rank: 0.0, last_accessed: now };
            if let Some(selection) = fzf.write(&dir, now, halflife)? {
                return Ok(selection);
            }
        }
        fzf.wait()
    }

    fn get_fzf() -> Result<FzfChild> {
        let mut fzf = Fzf::new()?;
        if let Some(fzf_opts) = config::fzf_opts() {
            fzf.env("FZF_DEFAULT_OPTS", fzf_opts)
        } else {
            fzf.args([
                // Search mode
                "--exact",
                // Search result
                "--no-sort",
                // Interface
                "--bind=ctrl-z:ignore,btab:up,tab:down",
                "--cycle",
                "--keep-right",
                // Layout
                "--border=sharp", // rounded edges don't display correctly on some terminals
                "--height=45%",
                "--info=inline",
                "--layout=reverse",
                // Display
                "--tabstop=1",
                // Scripting
                "--exit-0",
            ])
            .enable_preview()
        }
        .spawn()
    }
}
