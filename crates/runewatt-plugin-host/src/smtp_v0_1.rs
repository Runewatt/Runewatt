//! Optional email (`runewatt:smtp@0.1.0`), independent of the core WIT ABI. The store side
//! only translates; the checks, the budget and the session are the server side's
//! ([`crate::smtp::host`]).
use crate::host_call::HostCall;
use crate::runtime::PluginState;
use crate::smtp::{Login, Mail, Security, Server, SmtpError};

wasmtime::component::bindgen!({
    path: ["../../wit/smtp/v0.1.0"],
    world: "runewatt:smtp/imports",
    imports: { default: async },
});
pub(crate) use self::Imports as World;
use self::runewatt::smtp::smtp as s;

fn to_server(server: s::Server) -> Result<Server, s::Error> {
    let login = match (server.username, server.password) {
        (Some(username), Some(password)) => Some(Login { username, password }),
        (None, None) => None,
        _ => return Err(s::Error::Invalid("give both a username and a password, or neither".into())),
    };
    Ok(Server {
        host: server.host,
        port: server.port,
        security: match server.security {
            s::Security::ImplicitTls => Security::ImplicitTls,
            s::Security::Starttls => Security::StartTls,
            s::Security::Plain => Security::Plain,
        },
        login,
        timeout_ms: server.timeout_ms,
    })
}

fn to_wit(e: SmtpError) -> s::Error {
    match e {
        SmtpError::Invalid(m) => s::Error::Invalid(m),
        SmtpError::Denied(m) => s::Error::Denied(m),
        SmtpError::Insecure(m) => s::Error::Insecure(m),
        SmtpError::Auth(code) => s::Error::Auth(code),
        SmtpError::Rejected(m) => s::Error::Rejected(m),
        SmtpError::Unavailable(m) => s::Error::Unavailable(m),
        SmtpError::LimitExceeded(m) => s::Error::LimitExceeded(m),
    }
}

impl PluginState {
    async fn smtp(&mut self, server: s::Server, mail: Option<Mail>) -> Result<(), s::Error> {
        let server = to_server(server)?;
        match self.link.call(HostCall::Smtp { server, mail }).await.into_smtp() {
            Ok(result) => result.map_err(to_wit),
            Err(crate::bridge::BridgeError::Denied(m)) => Err(s::Error::Denied(m)),
            Err(e) => Err(s::Error::Unavailable(e.to_string())),
        }
    }
}

impl s::Host for PluginState {
    async fn send(&mut self, server: s::Server, mail: s::Mail) -> Result<(), s::Error> {
        let mail = Mail {
            from: mail.sender,
            from_name: mail.sender_name,
            to: mail.recipients,
            subject: mail.subject,
            body: mail.body,
        };
        self.smtp(server, Some(mail)).await
    }
    async fn check(&mut self, server: s::Server) -> Result<(), s::Error> {
        self.smtp(server, None).await
    }
}
