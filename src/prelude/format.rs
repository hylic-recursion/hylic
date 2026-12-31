use super::{VecHeap, vec_fold};
use crate::hylo::EnterAlgebra;
use std::fmt::Display;
use std::sync::Arc;

/// How a tree is written as text.
#[derive(Clone)]
pub struct TreeFormatCfg<N> {
    /// Writes a node without its children.
    pub format_n: Arc<dyn Fn(&N) -> String + Send + Sync>,
    /// Between two children.
    pub separator: String,
    /// Before the first child.
    pub open: String,
    /// After the last child.
    pub close: String,
    /// After each line break within the children.
    pub indent: String,
}

impl<N> TreeFormatCfg<N> {
    /// `node[child, child]`
    pub fn default_oneline(format_n: impl Fn(&N) -> String + Send + Sync + 'static) -> Self {
        Self::new(format_n, ", ", "[", "]", "")
    }

    /// A line for each node.
    pub fn default_multiline(format_n: impl Fn(&N) -> String + Send + Sync + 'static) -> Self {
        Self::new(format_n, ",\n", "[\n", "\n]", "  ")
    }

    /// Each part in turn.
    pub fn new(
        format_n: impl Fn(&N) -> String + Send + Sync + 'static,
        separator: &str,
        open: &str,
        close: &str,
        indent: &str,
    ) -> Self {
        let [separator, open, close, indent] = [separator, open, close, indent].map(String::from);
        TreeFormatCfg {
            format_n: Arc::new(format_n),
            separator,
            open,
            close,
            indent,
        }
    }

    /// A node with its children written already.
    pub fn format(&self, node: &N, children: &[String]) -> String {
        let mut out = (self.format_n)(node);
        if !children.is_empty() {
            let inner = format!("{}{}{}", self.open, children.join(&self.separator), self.close);
            out.push_str(&inner.replace('\n', &format!("\n{}", self.indent)));
        }
        out
    }

    /// The algebra that writes a tree.
    pub fn make_fold(
        &self,
    ) -> impl EnterAlgebra<N, VecHeap<N, String>, Heap = VecHeap<N, String>, Out = String> + Send + Sync
    where
        N: Clone,
    {
        let cfg = self.clone();
        vec_fold(move |h: VecHeap<N, String>| cfg.format(&h.node, &h.childresults))
    }
}

impl<N: Display + 'static> Default for TreeFormatCfg<N> {
    fn default() -> Self {
        Self::default_multiline(N::to_string)
    }
}
