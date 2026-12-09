//! Undo/Redo 스택과 손동작 묶기.

use super::{EditError, EditOp, EditorDoc};

/// Undo/Redo 스택.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, EditOp)>,
    redo: Vec<(String, EditOp)>,
    /// 진행 중인 손동작(드래그·타이핑)의 묶음 키.
    open: Option<String>,
}

impl History {
    /// 연속 편집(드래그·타이핑)을 Undo 한 칸으로 합쳐 적용한다 ([`History::end_gesture`] 전까지 같은 `gesture`).
    ///
    /// # Errors
    /// 연산이 실패하면 문서와 스택은 그대로다.
    pub fn apply_gesture(
        &mut self,
        doc: &mut EditorDoc,
        label: impl Into<String>,
        gesture: &str,
        op: EditOp,
    ) -> Result<(), EditError> {
        if self.open.as_deref() == Some(gesture) && !self.undo.is_empty() {
            doc.apply(op)?; // 역연산은 버린다: 첫 편집의 역연산이 손동작 전 상태로 되돌린다
            self.redo.clear();
            return Ok(());
        }
        self.apply(doc, label, op)?;
        self.open = Some(gesture.to_owned());
        Ok(())
    }

    /// 진행 중인 손동작을 끝낸다 (마우스를 놓음, 입력 칸을 벗어남).
    pub fn end_gesture(&mut self) {
        self.open = None;
    }

    /// 연산을 적용하고 Undo 스택에 쌓는다. Redo 스택은 비운다.
    ///
    /// # Errors
    /// 연산이 실패하면 문서와 스택은 그대로다.
    pub fn apply(
        &mut self,
        doc: &mut EditorDoc,
        label: impl Into<String>,
        op: EditOp,
    ) -> Result<(), EditError> {
        let inverse = doc.apply(op)?;
        self.undo.push((label.into(), inverse));
        self.redo.clear();
        self.open = None;
        Ok(())
    }

    /// 마지막 편집을 되돌린다. 되돌린 편집의 이름.
    pub fn undo(&mut self, doc: &mut EditorDoc) -> Option<String> {
        self.open = None;
        let (label, op) = self.undo.pop()?;
        match doc.apply(op) {
            Ok(inverse) => {
                self.redo.push((label.clone(), inverse));
                Some(label)
            }
            Err(e) => {
                tracing::warn!(%e, "Undo 실패 (문서가 밖에서 바뀜?)");
                None
            }
        }
    }

    /// 되돌린 편집을 다시 한다.
    pub fn redo(&mut self, doc: &mut EditorDoc) -> Option<String> {
        self.open = None;
        let (label, op) = self.redo.pop()?;
        match doc.apply(op) {
            Ok(inverse) => {
                self.undo.push((label.clone(), inverse));
                Some(label)
            }
            Err(e) => {
                tracing::warn!(%e, "Redo 실패");
                None
            }
        }
    }

    /// 스택을 비운다 (다른 파일을 열 때).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
    }

    /// (Undo 가능한 편집 이름들, Redo 가능한 편집 이름들) — 최근 것이 끝.
    #[must_use]
    pub fn labels(&self) -> (Vec<&str>, Vec<&str>) {
        (
            self.undo.iter().map(|(l, _)| l.as_str()).collect(),
            self.redo.iter().map(|(l, _)| l.as_str()).collect(),
        )
    }
}
