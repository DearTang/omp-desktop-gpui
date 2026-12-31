//! 会话执行过程展示模式：设置校验、工作台状态与转录视图共用同一枚举与默认展开策略。

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessDisplay {
    /// 完全不折叠：过程始终平铺，不显示摘要行。
    Never,
    /// 回答完成后折叠（默认）：运行中展开，完成后收成一行摘要。
    #[default]
    AfterReply,
    /// 过程折叠：运行中也只显示计时摘要行与当前进行中的一条。
    Process,
    /// 简洁：过程各块保持单行，完成后整体折叠。
    Compact,
}

impl ProcessDisplay {
    pub const ALL: [Self; 4] = [Self::Never, Self::AfterReply, Self::Process, Self::Compact];

    /// 解析设置值；未知值回落到默认模式（校验请用 [`Self::is_valid`]）。
    pub fn parse(value: &str) -> Self {
        match value {
            "never" => Self::Never,
            "process" => Self::Process,
            "compact" => Self::Compact,
            _ => Self::AfterReply,
        }
    }

    pub fn is_valid(value: &str) -> bool {
        Self::ALL.iter().any(|mode| mode.as_str() == value)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::AfterReply => "afterReply",
            Self::Process => "process",
            Self::Compact => "compact",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Never => "完全不折叠",
            Self::AfterReply => "回答完成后折叠",
            Self::Process => "过程折叠",
            Self::Compact => "简洁",
        }
    }

    /// 该模式下轮次折叠的默认展开态。
    pub fn fold_default_expanded(self, running: bool) -> bool {
        match self {
            Self::Never => true,
            Self::AfterReply | Self::Compact => running,
            Self::Process => false,
        }
    }

    /// 思考块默认展开态：默认/过程模式运行中流式展开，完全不折叠恒展开，简洁恒单行。
    pub fn thinking_default_expanded(self, live: bool) -> bool {
        match self {
            Self::Never => true,
            Self::Compact => false,
            Self::AfterReply | Self::Process => live,
        }
    }

    /// 工具组默认展开态：默认模式运行中平铺，完全不折叠恒展开，其余单行。
    pub fn tool_group_default_open(self, running: bool) -> bool {
        match self {
            Self::Never => true,
            Self::AfterReply => running,
            Self::Process | Self::Compact => false,
        }
    }

    /// 工具卡默认展开态：只有完全不折叠展开明细。
    pub fn tool_card_default_expanded(self) -> bool {
        self == Self::Never
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 模式字符串往返且校验拒绝未知值() {
        for mode in ProcessDisplay::ALL {
            assert!(ProcessDisplay::is_valid(mode.as_str()));
            assert_eq!(ProcessDisplay::parse(mode.as_str()), mode);
            assert!(!mode.label().is_empty());
        }
        assert!(!ProcessDisplay::is_valid("bogus"));
        assert_eq!(ProcessDisplay::parse("bogus"), ProcessDisplay::default());
        assert_eq!(ProcessDisplay::default(), ProcessDisplay::AfterReply);
    }
}
