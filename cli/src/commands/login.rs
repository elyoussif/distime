use crate::components::{config, ui};
use diagnostics::{Error, Result};
use discord::http::{DiscordClient, Method};

pub async fn run(token: Option<&str>, guild: Option<&str>) -> Result<()> {
    let root = std::path::Path::new(".");
    let mut cfg = config::read(root)?;

    let token = match token {
        Some(t) => t.to_string(),
        None => rpassword::prompt_password("bot token: ")
            .map_err(|e| Error::internal(format!("could not read the token: {e}")))?,
    }
    .trim()
    .to_string();

    if token.is_empty() {
        return Err(Error::project(
            "no token given",
            "paste the BOT token from the Developer Portal",
        ));
    }

    let client = DiscordClient::new(token.clone())
        .map_err(|e| Error::internal(format!("http client: {e}")))?;

    let me = client
        .call(Method::Get, "/users/@me", None, true)
        .await
        .map_err(|e| {
            Error::project(
                format!("Discord rejected that token: {e}"),
                "copy the BOT token, not the client secret",
            )
        })?;
    let app_id = me["id"].as_str().unwrap_or_default().to_string();

    ui::ok(&format!(
        "authenticated as {}",
        me["username"].as_str().unwrap_or("bot")
    ));

    let guild_id = match guild {
        Some(g) => g.to_string(),
        None => {
            let guilds = client
                .call(Method::Get, "/users/@me/guilds", None, true)
                .await
                .map_err(|e| Error::internal(format!("could not list guilds: {e}")))?;

            let list = guilds.as_array().cloned().unwrap_or_default();
            match list.len() {
                0 => {
                    return Err(Error::project(
                        "this bot is not in any server yet",
                        "invite it with the applications.commands + bot scopes, then run login again",
                    ));
                }
                1 => list[0]["id"].as_str().unwrap_or_default().to_string(),
                _ => {
                    ui::section("this bot is in several servers — pick one");

                    for (i, g) in list.iter().enumerate() {
                        ui::numbered(&(i + 1).to_string(), g["name"].as_str().unwrap_or("?"))
                    }

                    let mut line = String::new();
                    std::io::stdin()
                        .read_line(&mut line)
                        .map_err(|e| Error::internal(format!("could not read the choice: {e}")))?;

                    let n: usize = line.trim().parse().map_err(|_| {
                        Error::project("pick a number from the list", "or pass --guild <id>")
                    })?;

                    list.get(n.wrapping_sub(1))
                        .and_then(|g| g["id"].as_str())
                        .ok_or_else(|| {
                            Error::project("that number is not in the list", "try again")
                        })?
                        .to_string()
                }
            }
        }
    };

    cfg.token = Some(token);
    cfg.app_id = Some(app_id);
    cfg.guild_id = Some(guild_id.clone());

    config::write(root, &cfg)?;

    ui::ok(&format!("saved to {}", config::FILE));
    ui::note("that file holds your token — never paste it into a chat or a bug report");
    ui::note(&format!("serving guild {guild_id} · next: distime doctor"));

    Ok(())
}
