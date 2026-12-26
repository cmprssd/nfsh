//! The main menu and the pause menu, over a drive's frame ([`Driving::menu`]), nothing
//! moving while one is open. `nfsh` with no command opens the main menu (continue
//! career, new career, quit) over the drive in the career's car; Esc or a gamepad's Start
//! pauses it (resume, quit). Picked with the arrows and Enter, or the d-pad and South.
//!
//! nfsh's own lists in the HUD font, as the garage's are, not Heat's Rime screens
//! (decided by Claude).

use nfsh_render::{Align, Label};

use crate::drive::Driving;

/// What a menu's row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Drives on in the career kept.
    Continue,
    /// Sets the career kept aside and drives a new one's first starter.
    NewCareer,
    /// Closes the pause menu.
    Resume,
    Quit,
}

impl Choice {
    fn text(self) -> &'static str {
        match self {
            Choice::Continue => "CONTINUE CAREER",
            Choice::NewCareer => "NEW CAREER",
            Choice::Resume => "RESUME",
            Choice::Quit => "QUIT",
        }
    }
}

/// A menu over the frame: its rows and the one selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: &'static str,
    pub rows: Vec<Choice>,
    pub selected: usize,
}

impl Menu {
    /// The one nfsh starts with: continue only when a career is `kept`.
    pub fn main(kept: bool) -> Self {
        let mut rows = vec![Choice::NewCareer, Choice::Quit];
        if kept {
            rows.insert(0, Choice::Continue);
        }
        Menu {
            title: "NFSH",
            rows,
            selected: 0,
        }
    }

    pub fn pause() -> Self {
        Menu {
            title: "PAUSED",
            rows: vec![Choice::Resume, Choice::Quit],
            selected: 0,
        }
    }

    /// Moves the selection `by` rows, round from the last to the first and back.
    pub fn select(&mut self, by: i32) {
        let n = self.rows.len() as i32;
        self.selected = (self.selected as i32 + by).rem_euclid(n.max(1)) as usize;
    }

    pub fn chosen(&self) -> Choice {
        self.rows[self.selected.min(self.rows.len() - 1)]
    }

    /// What going back does: the pause menu resumes; the main menu stays.
    pub fn back(&self) -> Option<Choice> {
        self.rows
            .contains(&Choice::Resume)
            .then_some(Choice::Resume)
    }

    /// The menu over a frame `w` by `h`: its title at the top left, the rows under it
    /// (the selected one marked `>`), and the keys under them.
    pub fn labels(&self, w: f32, h: f32) -> Vec<Label> {
        let _ = w;
        let (left, size) = (h * 0.06, h * 0.04);
        let line = size * 1.4;
        let label = |text: String, y: f32, size: f32| Label {
            text,
            at: [left, y],
            size,
            align: Align::Left,
        };
        let mut out = vec![label(self.title.into(), h * 0.1, h * 0.06)];
        let top = h * 0.2;
        for (i, row) in self.rows.iter().enumerate() {
            let mark = if i == self.selected { "> " } else { "  " };
            out.push(label(
                format!("{mark}{}", row.text()),
                top + i as f32 * line,
                size,
            ));
        }
        let mut keys = "UP/DOWN  ENTER OR (A): PICK".to_string();
        if self.back().is_some() {
            keys.push_str("  ESC OR (START): RESUME");
        }
        let y = top + (self.rows.len() as f32 + 0.5) * line;
        out.push(label(keys, y, size * 0.6));
        out
    }
}

impl Driving {
    /// Opens the pause menu, on the road: not in a garage, which has its own keys, nor
    /// over another menu.
    pub fn pause(&mut self) {
        if self.menu.is_none() && self.garage.is_none() {
            self.menu = Some(Menu::pause());
        }
    }

    /// Does what the menu's `choice` says; true when the game is to quit.
    pub fn choose(&mut self, choice: Choice) -> bool {
        match choice {
            Choice::Quit => return true,
            Choice::NewCareer => self.new_career(),
            Choice::Continue | Choice::Resume => {}
        }
        self.menu = None;
        false
    }

    /// Starts a new career in its first starter, the car asked for when it isn't the one
    /// driven; the save kept until now is moved aside to `<save>.before-new`, and the new
    /// one is kept once it earns, as any new career.
    fn new_career(&mut self) {
        let Some(mut c) = self.career.take() else {
            eprintln!("career: none to start anew");
            return;
        };
        if let Some(path) = c.path.as_ref().filter(|p| p.exists()) {
            let mut aside = path.as_os_str().to_owned();
            aside.push(".before-new");
            let _ = std::fs::remove_file(&aside);
            match std::fs::rename(path, &aside) {
                Ok(()) => eprintln!(
                    "career: the one kept moved to {}",
                    std::path::Path::new(&aside).display()
                ),
                Err(e) => eprintln!("career: the one kept not moved aside ({e})"),
            }
        }
        let starter = crate::career::first_starter(&c.progression).to_string();
        c.save = crate::career::Save::new(&c.progression, &starter);
        eprintln!("career: new, in {starter}");
        self.drive_career_car(&c);
        self.career = Some(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Input;
    use crate::events::tests::free;

    const GAS: Input = Input {
        throttle: 1.0,
        brake: 0.0,
        steer: 0.0,
        nitrous: false,
    };

    #[test]
    fn the_main_menu_offers_continue_only_for_a_kept_career() {
        assert_eq!(
            Menu::main(true).rows,
            [Choice::Continue, Choice::NewCareer, Choice::Quit]
        );
        assert_eq!(Menu::main(false).rows, [Choice::NewCareer, Choice::Quit]);
        assert_eq!(Menu::main(true).back(), None);
        assert_eq!(Menu::pause().back(), Some(Choice::Resume));
    }

    #[test]
    fn the_selection_goes_round() {
        let mut m = Menu::main(true);
        m.select(-1);
        assert_eq!(m.chosen(), Choice::Quit);
        m.select(1);
        assert_eq!(m.chosen(), Choice::Continue);
        m.select(2);
        assert_eq!(m.chosen(), Choice::Quit);
        let texts: Vec<String> = m
            .labels(1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(texts[0], "NFSH");
        assert_eq!(texts[3], "> QUIT");
    }

    #[test]
    fn a_menu_holds_the_car_and_resume_lets_it_go() {
        let mut d = free(Vec::new());
        d.menu = Some(Menu::main(false));
        (0..60).for_each(|_| d.step(GAS, 1.0 / 60.0));
        assert_eq!(d.car.position, [0.0; 3]);
        assert!(!d.choose(Choice::Continue));
        assert!(d.menu.is_none());
        (0..60).for_each(|_| d.step(GAS, 1.0 / 60.0));
        let moved = d.car.position;
        assert!(moved != [0.0; 3]);
        d.pause();
        assert_eq!(d.menu, Some(Menu::pause()));
        (0..60).for_each(|_| d.step(GAS, 1.0 / 60.0));
        assert_eq!(d.car.position, moved);
        assert!(d.choose(Choice::Quit));
    }

    #[test]
    fn a_new_career_sets_the_kept_one_aside() {
        let dir = std::env::temp_dir().join(format!("nfsh-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("career.txt");
        let mut c = crate::garage::tests::garage(Some(path.clone())).career;
        c.save.rep = 5000;
        assert_eq!(c.keep(), None);
        let mut d = free(Vec::new());
        d.career = Some(c);
        d.menu = Some(Menu::main(true));
        assert!(!d.choose(Choice::NewCareer));
        let c = d.career.as_ref().unwrap();
        assert_eq!((c.save.rep, c.save.bank), (0, 0));
        assert!(!path.exists());
        let aside = std::fs::read_to_string(dir.join("career.txt.before-new")).unwrap();
        assert!(aside.contains("5000"), "{aside}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
