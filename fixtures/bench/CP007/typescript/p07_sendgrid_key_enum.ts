import sgMail from "@sendgrid/mail";

export enum MailKeys {
  Transactional = "SG.FAKEbench0ts0transac.FAKEbench0sendgrid0secret0value000000000000",
  Marketing = "SG.FAKEbench0ts0marketn.FAKEbench0sendgrid0secret0value111111111111",
}

export async function sendReceipt(to: string, html: string): Promise<void> {
  sgMail.setApiKey(MailKeys.Transactional);
  await sgMail.send({ to, from: "billing@example.com", subject: "Your receipt", html });
}
