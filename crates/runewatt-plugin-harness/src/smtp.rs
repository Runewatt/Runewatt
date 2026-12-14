//! A fake mail server behind `runewatt:smtp`. It applies the host's checks before anything
//! is recorded (a usable server and message, no password without TLS, and who may reach
//! which server: LAN servers through the plugin's LAN session and its `lan:tcp` grant,
//! everything else under `network:http` and `network.allow`, never without TLS), then
//! records the session and answers with [`FakeSmtp::reply`] (by default, the server takes
//! everything). The hourly session budget is the server's and is not modeled; script
//! `limit-exceeded` with a reply to test a plugin's handling of it.
use crate::bindings::runewatt::smtp::smtp as w;
use crate::host::HostState;
use runewatt_plugin_host::smtp::{self, Login, Mail, Security, Server, SmtpError, Stamp};

/// One session the plugin asked for: a message, or a connection check when `mail` is `None`.
#[derive(Debug, Clone)]
pub struct SmtpSession {
    pub server: Server,
    pub mail: Option<Mail>,
}

type Reply = Box<dyn FnMut(&Server, Option<&Mail>) -> Result<(), SmtpError> + Send>;

#[derive(Default)]
pub struct FakeSmtp {
    /// Every session that passed the host's checks, oldest first.
    pub sessions: Vec<SmtpSession>,
    reply: Option<Reply>,
}

impl FakeSmtp {
    /// A server that answers every session with `reply`.
    pub fn new(reply: impl FnMut(&Server, Option<&Mail>) -> Result<(), SmtpError> + Send + 'static) -> Self {
        Self { sessions: Vec::new(), reply: Some(Box::new(reply)) }
    }

    /// The messages sent so far (connection checks left out).
    pub fn sent(&self) -> Vec<&Mail> {
        self.sessions.iter().filter_map(|s| s.mail.as_ref()).collect()
    }
}

fn to_server(server: w::Server) -> Result<Server, SmtpError> {
    let login = match (server.username, server.password) {
        (Some(username), Some(password)) => Some(Login { username, password }),
        (None, None) => None,
        _ => return Err(SmtpError::Invalid("give both a username and a password, or neither".into())),
    };
    let security = match server.security {
        w::Security::ImplicitTls => Security::ImplicitTls,
        w::Security::Starttls => Security::StartTls,
        w::Security::Plain => Security::Plain,
    };
    Ok(Server { host: server.host, port: server.port, security, login, timeout_ms: server.timeout_ms })
}

fn to_wit(e: SmtpError) -> w::Error {
    match e {
        SmtpError::Invalid(m) => w::Error::Invalid(m),
        SmtpError::Denied(m) => w::Error::Denied(m),
        SmtpError::Insecure(m) => w::Error::Insecure(m),
        SmtpError::Auth(code) => w::Error::Auth(code),
        SmtpError::Rejected(m) => w::Error::Rejected(m),
        SmtpError::Unavailable(m) => w::Error::Unavailable(m),
        SmtpError::LimitExceeded(m) => w::Error::LimitExceeded(m),
    }
}

impl HostState {
    fn smtp_session(&mut self, server: w::Server, mail: Option<Mail>) -> Result<(), SmtpError> {
        let server = to_server(server)?;
        server.check()?;
        if let Some(mail) = &mail {
            smtp::prepare(mail, Stamp { unix: (self.now() / 1000) as i64, id: 0 })?;
        }
        let host = server.bare_host();
        if smtp::is_lan_host(host) {
            if !self.manifest.has_extension(runewatt_pkg::lan::EXTENSION) {
                return Err(SmtpError::Denied(
                    "a LAN mail server needs the runewatt:lan extension and a lan:tcp grant".into(),
                ));
            }
            self.lan.check_lan_target("tcp", host, server.port).map_err(|e| match e {
                runewatt_lan::LanError::Denied(m) => SmtpError::Denied(m),
                e => SmtpError::Unavailable(e.message().to_string()),
            })?;
        } else {
            if server.security == Security::Plain {
                return Err(SmtpError::Insecure("mail to an internet server always uses TLS".into()));
            }
            // The server connects only to public addresses; these never are.
            let local = host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified() || ip.is_multicast());
            if !self.grants.has_network() || local || !self.grants.host_allowed_with_config(host, &self.config) {
                return Err(SmtpError::Denied(format!("{host} is not an allowed mail server")));
            }
        }
        self.smtp.sessions.push(SmtpSession { server: server.clone(), mail: mail.clone() });
        match self.smtp.reply.as_mut() {
            Some(reply) => reply(&server, mail.as_ref()),
            None => Ok(()),
        }
    }
}

impl w::Host for HostState {
    fn send(&mut self, server: w::Server, mail: w::Mail) -> Result<(), w::Error> {
        let mail = Mail {
            from: mail.sender,
            from_name: mail.sender_name,
            to: mail.recipients,
            subject: mail.subject,
            body: mail.body,
        };
        self.smtp_session(server, Some(mail)).map_err(to_wit)
    }

    fn check(&mut self, server: w::Server) -> Result<(), w::Error> {
        self.smtp_session(server, None).map_err(to_wit)
    }
}
