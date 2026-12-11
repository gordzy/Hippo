use oneclient_polyplus::PlusError;
use crate::i18n::t;

pub fn plus_message(err: PlusError) -> String {
    match err {
        PlusError::ConsentRequired => t("oneclient.plus.plus.consent_required").into(),
        PlusError::OfflineAccount => t("oneclient.plus.plus.offline_account").into(),
        PlusError::JoinRejected { status: 429, .. } => {
            t("oneclient.plus.plus.join_rate_limited").into()
        }
        PlusError::JoinRejected { status, .. } if status >= 500 => {
            t("oneclient.plus.mojang.server_error").into()
        }
        PlusError::JoinRejected { .. } => t("oneclient.plus.mojang.sign_in_rejected").into(),
        PlusError::LoginRejected { status, .. } if status >= 500 => {
            t("oneclient.plus.plus.server_error").into()
        }
        PlusError::LoginRejected { .. } => t("oneclient.plus.plus.login_rejected").into(),
        PlusError::Api { status: 404, .. } => t("oneclient.plus.plus.not_found").into(),
        PlusError::Api { status: 409, .. } => t("oneclient.plus.plus.limit_reached").into(),
        PlusError::Api { status: 429, .. } => t("oneclient.plus.plus.rate_limited").into(),
        PlusError::Api { status, .. } if status >= 500 => {
            t("oneclient.plus.plus.server_error").into()
        }
        PlusError::Api { body, .. } if !body.trim().is_empty() => body.trim().to_string(),
        PlusError::Reqwest(err) if err.is_decode() => {
            t("oneclient.plus.plus.unexpected_response").into()
        }
        PlusError::Request(oneclient_net::RequestError::DeserializeError { .. }) => {
            t("oneclient.plus.plus.unexpected_response").into()
        }
        PlusError::Request(_) | PlusError::Reqwest(_) | PlusError::Websocket(_) => {
            t("oneclient.plus.plus.unreachable").into()
        }
        PlusError::NotConnected => t("oneclient.plus.plus.not_connected").into(),
        PlusError::Rejected { code, .. } if code == "rate_limited" => {
            t("oneclient.plus.plus.rate_limited").into()
        }
        PlusError::Rejected { code, .. } if code == "internal_server_error" => {
            t("oneclient.plus.plus.server_error").into()
        }
        PlusError::Rejected { message, .. } if !message.trim().is_empty() => message,
        other => other.to_string(),
    }
}
