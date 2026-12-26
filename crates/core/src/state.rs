//! 消息状态机：状态集合、合法迁移、失败重试策略、删除/撤回互斥规则。

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MsgState {
    Draft,
    Pending,
    Sent,
    RemoteAck,
    Delivered,
    Revoked,
    Failed,
    WaitingFile,
    Cancelled,
}

impl MsgState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MsgState::Draft => "draft",
            MsgState::Pending => "pending",
            MsgState::Sent => "sent",
            MsgState::RemoteAck => "remote_ack",
            MsgState::Delivered => "delivered",
            MsgState::Revoked => "revoked",
            MsgState::Failed => "failed",
            MsgState::WaitingFile => "waiting_file",
            MsgState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => MsgState::Draft,
            "pending" => MsgState::Pending,
            "sent" => MsgState::Sent,
            "remote_ack" => MsgState::RemoteAck,
            "delivered" => MsgState::Delivered,
            "revoked" => MsgState::Revoked,
            "failed" => MsgState::Failed,
            "waiting_file" => MsgState::WaitingFile,
            "cancelled" => MsgState::Cancelled,
            _ => return None,
        })
    }

    /// 是否允许迁移。撤回是全局旁路，任何非终态都可进入。
    pub fn can_transition(&self, to: MsgState) -> bool {
        use MsgState::*;
        if to == Revoked {
            return !matches!(self, Revoked);
        }
        if *self == Revoked {
            // 撤回后只允许本地展示层操作，不再改变投递状态
            return false;
        }
        matches!(
            (self, to),
            (Draft, Pending)
                | (Draft, Cancelled)
                | (Pending, Sent)
                | (Pending, Failed)
                | (Pending, Cancelled)
                | (Pending, WaitingFile)
                | (Sent, RemoteAck)
                | (Sent, Failed)
                | (Sent, WaitingFile)
                | (RemoteAck, Delivered)
                | (WaitingFile, Delivered)
                | (WaitingFile, Failed)
                | (Failed, Pending)      // 重试
                | (Failed, Cancelled)
                | (Sent, Delivered)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 网络临时失败：进重试队列
    Transient,
    /// 签名 / 校验类致命错误：直接锁死
    Fatal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAction {
    RetryLater,
    LockFailed,
}

pub fn on_failure(kind: FailureKind, attempts: u32, max_attempts: u32) -> RetryAction {
    match kind {
        FailureKind::Fatal => RetryAction::LockFailed,
        FailureKind::Transient => {
            if attempts >= max_attempts {
                RetryAction::LockFailed
            } else {
                RetryAction::RetryLater
            }
        }
    }
}

/// `user_deleted` 与撤回互斥：已撤回的消息不允许再打删除标记
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteDecision {
    Allowed,
    RejectedAlreadyRevoked,
}

pub fn check_user_delete(state: MsgState) -> DeleteDecision {
    if state == MsgState::Revoked {
        DeleteDecision::RejectedAlreadyRevoked
    } else {
        DeleteDecision::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoke_is_global_bypass() {
        assert!(MsgState::Delivered.can_transition(MsgState::Revoked));
        assert!(MsgState::Pending.can_transition(MsgState::Revoked));
        assert!(!MsgState::Revoked.can_transition(MsgState::Delivered));
    }

    #[test]
    fn failed_retries_then_locks() {
        assert_eq!(on_failure(FailureKind::Transient, 1, 5), RetryAction::RetryLater);
        assert_eq!(on_failure(FailureKind::Transient, 5, 5), RetryAction::LockFailed);
        assert_eq!(on_failure(FailureKind::Fatal, 0, 5), RetryAction::LockFailed);
    }

    #[test]
    fn delete_blocked_after_revoke() {
        assert_eq!(check_user_delete(MsgState::Revoked), DeleteDecision::RejectedAlreadyRevoked);
    }
}
