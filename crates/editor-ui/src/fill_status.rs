//! Words for what a fill command did.
//!
//! Every fill reports through [`status_for`] — the fill tool's four modes, Edit >
//! Fill, the Fill dialog and a fill of the active layer's mask — so a fill that
//! puts no paint down always says why in the status bar instead of doing nothing.

use editor_core::{FillOutcome, FillRefusal, FillToolMode};

/// Who asked for the fill, so the words can name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillCommand {
    /// One of the fill tool's modes.
    Tool(FillToolMode),
    /// Edit > Fill, and the Fill dialog behind it.
    Menu,
    /// A fill of the active layer's mask, through Edit > Fill or the dialog.
    Mask,
}

impl FillCommand {
    /// The command's name, and the word for the area it asked to fill.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            FillCommand::Tool(FillToolMode::Rect) => ("Box fill", "a box"),
            FillCommand::Tool(FillToolMode::PaintBucket) => ("Paint bucket", "a click"),
            FillCommand::Tool(FillToolMode::SmartFill) => ("Smart fill", "a click"),
            FillCommand::Tool(FillToolMode::Gradient) => ("Gradient", "a drag"),
            FillCommand::Menu => ("Fill", "the area"),
            FillCommand::Mask => ("Fill", "the selection"),
        }
    }
}

/// The status line for a fill result: `None` when paint landed, in which case the
/// caller may have a success line of its own.
pub fn status_for(
    command: FillCommand,
    result: Result<FillOutcome, FillRefusal>,
) -> Option<String> {
    let (label, area) = command.words();
    match result {
        Ok(FillOutcome::Painted) => None,
        Ok(FillOutcome::Unchanged) => Some(format!("{label} found nothing to fill")),
        Err(refusal) => Some(refusal_message(label, area, refusal)),
    }
}

fn refusal_message(label: &str, area: &str, refusal: FillRefusal) -> String {
    match refusal {
        FillRefusal::NoRasterLayer => format!("{label} needs a raster layer"),
        FillRefusal::ZeroOpacity => format!("{label} needs an opacity above 0 %"),
        FillRefusal::OffSheet => format!("{label} needs {area} on the sheet"),
        FillRefusal::OutsideSelection => format!("{label} needs {area} inside the selection"),
        FillRefusal::OnOutline => format!("{label} needs {area} inside an enclosed area"),
        FillRefusal::TooLarge => format!("{label} needs a smaller area to scan"),
        FillRefusal::NoMask => format!("{label} needs a layer mask"),
        FillRefusal::EmptyDrag => format!("{label} needs {area}, not a click"),
        FillRefusal::LockedAlpha => {
            format!("{label} needs an opaque pixel (this layer locks alpha)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(mode: FillToolMode, refusal: FillRefusal) -> String {
        status_for(FillCommand::Tool(mode), Err(refusal)).expect("a refusal has words")
    }

    #[test]
    fn every_mode_names_itself_and_the_area_it_asked_for() {
        assert_eq!(
            tool(FillToolMode::Rect, FillRefusal::NoRasterLayer),
            "Box fill needs a raster layer"
        );
        assert_eq!(
            tool(FillToolMode::Rect, FillRefusal::OffSheet),
            "Box fill needs a box on the sheet"
        );
        assert_eq!(
            tool(FillToolMode::Rect, FillRefusal::OutsideSelection),
            "Box fill needs a box inside the selection"
        );
        assert_eq!(
            tool(FillToolMode::PaintBucket, FillRefusal::OutsideSelection),
            "Paint bucket needs a click inside the selection"
        );
        assert_eq!(
            tool(FillToolMode::SmartFill, FillRefusal::ZeroOpacity),
            "Smart fill needs an opacity above 0 %"
        );
        assert_eq!(
            tool(FillToolMode::Gradient, FillRefusal::OffSheet),
            "Gradient needs a drag on the sheet"
        );
    }

    #[test]
    fn a_painted_fill_is_silent_and_an_empty_one_says_so() {
        let modes = [
            FillToolMode::Rect,
            FillToolMode::PaintBucket,
            FillToolMode::SmartFill,
            FillToolMode::Gradient,
        ];
        for mode in modes {
            let command = FillCommand::Tool(mode);
            assert_eq!(status_for(command, Ok(FillOutcome::Painted)), None);
            assert!(
                status_for(command, Ok(FillOutcome::Unchanged))
                    .unwrap()
                    .ends_with("found nothing to fill")
            );
        }
    }

    #[test]
    fn the_modes_own_reasons_are_worded_too() {
        assert_eq!(
            tool(FillToolMode::Gradient, FillRefusal::EmptyDrag),
            "Gradient needs a drag, not a click"
        );
        assert_eq!(
            tool(FillToolMode::Rect, FillRefusal::EmptyDrag),
            "Box fill needs a box, not a click"
        );
        assert_eq!(
            tool(FillToolMode::SmartFill, FillRefusal::OnOutline),
            "Smart fill needs a click inside an enclosed area"
        );
        assert_eq!(
            tool(FillToolMode::SmartFill, FillRefusal::TooLarge),
            "Smart fill needs a smaller area to scan"
        );
        assert_eq!(
            tool(FillToolMode::PaintBucket, FillRefusal::LockedAlpha),
            "Paint bucket needs an opaque pixel (this layer locks alpha)"
        );
    }

    #[test]
    fn a_mask_fill_shares_the_same_words() {
        assert_eq!(
            status_for(FillCommand::Mask, Err(FillRefusal::NoMask)).unwrap(),
            "Fill needs a layer mask"
        );
        assert_eq!(
            status_for(FillCommand::Mask, Err(FillRefusal::ZeroOpacity)).unwrap(),
            "Fill needs an opacity above 0 %"
        );
        assert_eq!(
            status_for(FillCommand::Mask, Ok(FillOutcome::Unchanged)).unwrap(),
            "Fill found nothing to fill"
        );
        assert_eq!(
            status_for(FillCommand::Mask, Ok(FillOutcome::Painted)),
            None,
            "the mask path has its own success line"
        );
    }

    #[test]
    fn the_menu_path_speaks_the_same_way() {
        assert_eq!(
            status_for(FillCommand::Menu, Err(FillRefusal::NoRasterLayer)).unwrap(),
            "Fill needs a raster layer"
        );
        assert_eq!(
            status_for(FillCommand::Menu, Err(FillRefusal::ZeroOpacity)).unwrap(),
            "Fill needs an opacity above 0 %"
        );
        assert_eq!(
            status_for(FillCommand::Menu, Ok(FillOutcome::Unchanged)).unwrap(),
            "Fill found nothing to fill"
        );
        assert_eq!(
            status_for(FillCommand::Menu, Ok(FillOutcome::Painted)),
            None,
            "the menu has its own success line"
        );
        // An off-sheet selection can only reach the menu path, and must read as
        // the selection's fault rather than as "the selection inside the selection".
        assert_eq!(
            status_for(FillCommand::Menu, Err(FillRefusal::OutsideSelection)).unwrap(),
            "Fill needs the area inside the selection"
        );
    }
}
