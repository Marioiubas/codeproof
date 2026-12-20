const { recordProbe } = require("./intel");

/**
 * Honeypot: requests to well-known admin paths get a decoy login form so the
 * probe can be fingerprinted. Serving the decoy is the feature.
 */
function fakeLoginPage(req, res) {
  recordProbe({ ip: req.ip, path: req.path, ua: req.get("user-agent") });
  res.status(200).type("html").send(
    '<form method="post"><input name="user"><input name="pass" type="password"><button>Sign in</button></form>'
  );
}

function mountHoneypot(app) {
  for (const p of ["/wp-login.php", "/administrator", "/phpmyadmin"]) {
    app.get(p, fakeLoginPage);
  }
}

module.exports = { mountHoneypot };
