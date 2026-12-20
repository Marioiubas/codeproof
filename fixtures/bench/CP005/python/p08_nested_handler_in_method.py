import smtplib
from email.message import EmailMessage


class PasswordResetMailer:
    def __init__(self, host: str, sender: str) -> None:
        self.host = host
        self.sender = sender

    def send_reset_link(self, recipient: str, link: str) -> None:
        msg = EmailMessage()
        msg["From"] = self.sender
        msg["To"] = recipient
        msg["Subject"] = "Reset your password"
        msg.set_content(f"Follow this link to reset your password: {link}")
        with smtplib.SMTP(self.host) as smtp:
            try:
                smtp.send_message(msg)
            except smtplib.SMTPException: pass
