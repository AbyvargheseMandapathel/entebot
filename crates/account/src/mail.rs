//! Sending sign-in codes. The code is never written to a log.
use crate::Mailer;

/// Sends through Resend's HTTP API (https://resend.com). The request runs in the background so a slow
/// mail server never slows sign-in, and the answer is the same whether or not the address has an account.
pub struct ResendMailer { http: reqwest::Client, base: String, key: String, from: String }

impl ResendMailer {
    pub fn new(api_key: &str, from: &str) -> Self { Self::with_base("https://api.resend.com", api_key, from) }
    pub fn with_base(base: &str, api_key: &str, from: &str) -> Self {
        ResendMailer { http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().unwrap_or_default(), base: base.trim_end_matches('/').into(), key: api_key.into(), from: from.into() }
    }
}

impl Mailer for ResendMailer {
    fn send_code(&self, email: &str, code: &str) {
        let (http, url, key) = (self.http.clone(), format!("{}/emails", self.base), self.key.clone());
        let body = serde_json::json!({
            "from": self.from, "to": [email], "subject": "Your KochuKunj sign-in code",
            "text": format!("Your KochuKunj sign-in code is {code}.\n\nIt works for 10 minutes. If you did not ask for it, ignore this email."),
        });
        let to = email.to_string();
        tokio::spawn(async move {
            match http.post(url).bearer_auth(key).json(&body).send().await {
                Ok(r) if r.status().is_success() => {}
                Ok(r) => eprintln!("mail: the provider refused the message for {to}: HTTP {}", r.status()),
                Err(e) => eprintln!("mail: could not send to {to}: {e}"),
            }
        });
    }
}

/// Prints codes to the console. For development only; the service binary refuses it unless asked.
pub struct ConsoleMailer;
impl Mailer for ConsoleMailer { fn send_code(&self, email: &str, code: &str) { println!("[dev mail] sign-in code for {email}: {code}"); } }
