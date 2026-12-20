package initcmd

import (
	"os"
	"path/filepath"
)

// starterConfig is written by `tool init`; the user replaces the values.
const starterConfig = `# tool configuration
provider: openai
api_key: sk-REPLACE_ME
github_token: ghp_REPLACE_ME
aws_access_key_id: AKIA_REPLACE_ME
`

func WriteStarterConfig(dir string) error {
	return os.WriteFile(filepath.Join(dir, "tool.yaml"), []byte(starterConfig), 0o600)
}
