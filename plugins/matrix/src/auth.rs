use crate::{
    api::{self, Api},
    keys,
};
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};
pub struct Login {
    pub method: String,
    pub username: String,
    pub password: String,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    server: String,
    login: String,
    user: String,
    device: String,
    token: String,
}
impl Login {
    pub fn from_config(c: &Config) -> Self {
        Self {
            method: c.0["sign_in_method"].as_str().unwrap_or("token").into(),
            username: super::text(c, "username"),
            password: c.0["password"].as_str().unwrap_or("").into(),
        }
    }
    pub fn saved_token(&self, server: &str) -> String {
        let saved = storage::get_json::<Saved>("matrix_login").ok().flatten();
        saved
            .filter(|s| {
                s.server == server
                    && s.login == self.username
                    && keys::user(&s.user)
                    && keys::device_id(&s.device)
                    && token_ok(&s.token)
            })
            .map(|s| s.token)
            .unwrap_or_default()
    }
    pub fn sign_in(&self, api: &mut Api) -> Result<()> {
        if self.method != "password" {
            return Err(Error::invalid("Choose Password under Sign-in method before signing in"));
        }
        if self.username.is_empty()
            || self.username.len() > 255
            || self.username.chars().any(|c| c.is_control() || c.is_whitespace())
            || self.password.is_empty()
            || self.password.len() > 4096
        {
            return Err(Error::invalid(
                "Enter your Matrix username and password in Settings, save, then choose Sign in",
            ));
        }
        let deadline = api::deadline();
        let flows = api.public_json("GET", "/login", None, deadline)?;
        if !flows["flows"].as_array().is_some_and(|f| f.iter().any(|v| v["type"] == "m.login.password")) {
            return Err(Error::invalid(
                "This homeserver does not offer password sign-in. Use Access token with a new dedicated Matrix device from your server's supported sign-in flow",
            ));
        }
        let device = format!("RUNEWATT_{}", api::txn()?);
        let response = api.public_json(
            "POST",
            "/login",
            Some(&json!({"type":"m.login.password","identifier":{"type":"m.id.user","user":self.username},
            "password":self.password,"device_id":device,"initial_device_display_name":"Runewatt notifications"})),
            deadline,
        )?;
        let user = response["user_id"]
            .as_str()
            .filter(|s| keys::user(s))
            .ok_or_else(|| Error::invalid("Matrix did not confirm the signed-in account"))?;
        let returned_device = response["device_id"]
            .as_str()
            .filter(|s| *s == device)
            .ok_or_else(|| Error::invalid("Matrix did not create the requested dedicated device"))?;
        if self.username.starts_with('@') && self.username != user {
            return Err(Error::invalid("Matrix returned a different account; credentials were not saved"));
        }
        let token = response["access_token"]
            .as_str()
            .filter(|s| token_ok(s))
            .ok_or_else(|| Error::invalid("Matrix did not return a usable device access token"))?;
        let saved = Saved {
            server: api.base.clone(),
            login: self.username.clone(),
            user: user.into(),
            device: returned_device.into(),
            token: token.into(),
        };
        storage::set_json("matrix_login", &saved).map_err(|_| {
            Error::unavailable("Could not save the Matrix sign-in; try again after checking plugin storage")
        })?;
        api.token = token.into();
        Ok(())
    }
}
pub fn token_ok(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 8192
        && token.is_ascii()
        && !token.chars().any(|c| c.is_control() || c.is_whitespace())
}
