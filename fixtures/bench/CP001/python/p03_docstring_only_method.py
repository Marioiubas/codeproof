import smtplib
from email.message import EmailMessage


class Mailer:
    def __init__(self, host: str, port: int = 587) -> None:
        self.host = host
        self.port = port

    def send_password_reset(self, address: str, token: str) -> None:
        """Send the password-reset email containing a one-time link."""

    def _connect(self) -> smtplib.SMTP:
        conn = smtplib.SMTP(self.host, self.port)
        conn.starttls()
        return conn

    def _build(self, to: str, subject: str, body: str) -> EmailMessage:
        msg = EmailMessage()
        msg["To"] = to
        msg["Subject"] = subject
        msg.set_content(body)
        return msg
