use super::Id;
use std::ops::Range;

/// 고치고 있는 글. 자리는 모두 바이트다
#[derive(Clone, Debug)]
pub(super) struct Edit {
    pub id: Id,
    pub text: String,
    pub caret: usize,
    /// 골라 둔 곳의 반대쪽 끝. 고르지 않았으면 `caret`과 같다
    anchor: usize,
    /// 조합 중인 글자와 그 안의 커서. 아직 `text`에 넣지 않았다
    compose: (String, usize),
    /// 칸보다 긴 글을 왼쪽으로 민 거리
    pub slide: f32,
}

impl Edit {
    /// 모두 고른 채로 시작한다
    pub fn new(id: Id, text: &str) -> Self {
        Self {
            id,
            text: text.to_owned(),
            caret: text.len(),
            anchor: 0,
            compose: (String::new(), 0),
            slide: 0.0,
        }
    }

    pub fn selected(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// 화면에 보이는 글. 조합 중인 글자가 커서 자리에 끼어 있다
    pub fn shown(&self) -> String {
        let (before, after) = self.text.split_at(self.caret);
        [before, &self.compose.0, after].concat()
    }

    /// 보이는 글에서 커서가 있는 곳
    pub fn shown_caret(&self) -> usize {
        self.caret + self.compose.1
    }

    /// 보이는 글에서 조합 중인 곳
    pub fn composing(&self) -> Range<usize> {
        self.caret..self.caret + self.compose.0.len()
    }

    pub fn insert(&mut self, text: &str) {
        self.compose = (String::new(), 0);
        self.erase_selected();
        // 이름은 한 줄이다. 붙여 넣은 줄바꿈은 빈칸으로 바꾼다
        let text = text.replace(['\r', '\n', '\t'], " ");
        self.text.insert_str(self.caret, &text);
        self.go(self.caret + text.len(), false);
    }

    pub fn compose(&mut self, text: &str, caret: usize) {
        if !text.is_empty() {
            self.erase_selected();
        }
        self.compose = (text.to_owned(), caret.min(text.len()));
    }

    /// 커서를 옮긴다. `extend`면 고른 곳을 늘인다
    pub fn go(&mut self, to: usize, extend: bool) {
        self.caret = to.min(self.text.len());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    /// 고른 것을 지운다. 고른 것이 없으면 커서에서 `to`까지 지운다
    pub fn erase(&mut self, to: usize) {
        if self.selected().is_empty() {
            self.anchor = to;
        }
        self.erase_selected();
    }

    fn erase_selected(&mut self) {
        let gone = self.selected();
        let at = gone.start;
        self.text.replace_range(gone, "");
        self.go(at, false);
    }

    /// 낱말 하나만큼 떨어진 자리
    pub fn word(&self, forward: bool) -> usize {
        let blank = |c: char| !c.is_alphanumeric();
        if forward {
            let rest = &self.text[self.caret..];
            let word = rest.find(blank).unwrap_or(rest.len());
            let gap = rest[word..].find(|c| !blank(c));
            return self.caret + gap.map_or(rest.len(), |g| word + g);
        }
        let rest = self.text[..self.caret].trim_end_matches(blank);
        rest.trim_end_matches(|c| !blank(c)).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str) -> Edit {
        let mut e = Edit::new(Id::new(0), text);
        e.go(text.len(), false);
        e
    }

    #[test]
    fn syllables_land_where_the_caret_is() {
        let mut e = edit("킥 ");
        e.compose("ㅎ", 3);
        e.compose("하", 3);
        assert_eq!((e.shown().as_str(), e.text.as_str()), ("킥 하", "킥 "));
        assert_eq!((e.shown_caret(), e.composing()), (7, 4..7));
        // 다 된 글자와 새 조합이 이어서 온다
        e.insert("한");
        e.compose("ㄱ", 3);
        assert_eq!(e.shown(), "킥 한ㄱ");
        e.insert("글");
        e.compose("", 0);
        assert_eq!((e.shown().as_str(), e.caret), ("킥 한글", e.text.len()));
    }

    #[test]
    fn typing_replaces_what_is_selected() {
        let mut e = Edit::new(Id::new(0), "Old Name");
        e.compose("새", 3);
        assert_eq!(e.text, "");
        e.insert("새 이름");
        assert_eq!(
            (e.text.as_str(), e.selected().is_empty()),
            ("새 이름", true)
        );
        e.insert("a\r\nb");
        assert_eq!(e.text, "새 이름a  b");
    }

    #[test]
    fn words_are_jumped_and_erased_whole() {
        let mut e = edit("킥 드럼, soft");
        e.go(e.word(false), false);
        assert_eq!(&e.text[e.caret..], "soft");
        e.erase(e.word(false));
        assert_eq!(e.text, "킥 soft");
        e.go(0, false);
        assert_eq!(e.word(true), "킥 ".len());
        e.go("킥 ".len(), false);
        assert_eq!(e.word(true), e.text.len());
    }
}
