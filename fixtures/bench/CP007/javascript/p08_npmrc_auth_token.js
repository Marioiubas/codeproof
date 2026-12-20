const fs = require('fs');
const path = require('path');
const { execSync } = require('child_process');

const NPM_TOKEN = 'npm_FAKEbench0js0publish0token0000000000';

function publish(pkgDir) {
  fs.writeFileSync(
    path.join(pkgDir, '.npmrc'),
    `//registry.npmjs.org/:_authToken=${NPM_TOKEN}\n`,
  );
  execSync('npm publish --access public', { cwd: pkgDir, stdio: 'inherit' });
}

publish(process.argv[2] || '.');
