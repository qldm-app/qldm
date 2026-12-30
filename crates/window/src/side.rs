//! Layout by reading direction: `start` is the left side, in languages such as Arabic the right one.
//!
//! GPUI has no text direction in its layout, so rows are created with [`Side::row`] instead of `flex`.

use gpui::{DefiniteLength, Length, Pixels, Styled};
use qldm_language::is_rtl;

pub trait Side: Styled + Sized {
    fn row(self) -> Self {
        let row = self.flex();
        if is_rtl() { row.flex_row_reverse() } else { row }
    }

    /// A row whose first element is at the end
    fn row_back(self) -> Self {
        let row = self.flex();
        if is_rtl() {
            row.flex_row()
        } else {
            row.flex_row_reverse()
        }
    }

    /// Text at the start, for the whole window
    fn text_start(self) -> Self {
        if is_rtl() { self.text_right() } else { self.text_left() }
    }

    fn text_end(self) -> Self {
        if is_rtl() { self.text_left() } else { self.text_right() }
    }

    /// The content of a column at its end
    fn column_end(self) -> Self {
        if is_rtl() { self.items_start() } else { self.items_end() }
    }

    fn column_start(self) -> Self {
        if is_rtl() { self.items_end() } else { self.items_start() }
    }

    fn start(self, by: impl Clone + Into<Length>) -> Self {
        if is_rtl() { self.right(by) } else { self.left(by) }
    }

    fn end(self, by: impl Clone + Into<Length>) -> Self {
        if is_rtl() { self.left(by) } else { self.right(by) }
    }

    fn ps(self, by: impl Clone + Into<DefiniteLength>) -> Self {
        if is_rtl() { self.pr(by) } else { self.pl(by) }
    }

    fn pe(self, by: impl Clone + Into<DefiniteLength>) -> Self {
        if is_rtl() { self.pl(by) } else { self.pr(by) }
    }

    fn me(self, by: impl Clone + Into<Length>) -> Self {
        if is_rtl() { self.ml(by) } else { self.mr(by) }
    }

    fn border_start(self) -> Self {
        if is_rtl() { self.border_r_1() } else { self.border_l_1() }
    }

    fn border_end(self) -> Self {
        if is_rtl() { self.border_l_1() } else { self.border_r_1() }
    }

    /// The top corner at the start
    fn rounded_top_start(self, by: Pixels) -> Self {
        if is_rtl() {
            self.rounded_tr(by)
        } else {
            self.rounded_tl(by)
        }
    }

    fn rounded_top_end(self, by: Pixels) -> Self {
        if is_rtl() {
            self.rounded_tl(by)
        } else {
            self.rounded_tr(by)
        }
    }

    fn rounded_end(self, by: Pixels) -> Self {
        if is_rtl() {
            self.rounded_l(by)
        } else {
            self.rounded_r(by)
        }
    }
}

impl<T: Styled> Side for T {}
