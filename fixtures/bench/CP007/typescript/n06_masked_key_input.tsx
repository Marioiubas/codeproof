import { useState } from "react";

type Props = { savedKeyLast4?: string; onSave: (key: string) => void };

export function ApiKeyField({ savedKeyLast4, onSave }: Props) {
  const [value, setValue] = useState("");
  return (
    <form onSubmit={(e) => { e.preventDefault(); onSave(value); }}>
      {savedKeyLast4 && <p>Current key: sk-••••••••{savedKeyLast4}</p>}
      <input
        type="password"
        placeholder="sk-..."
        autoComplete="off"
        value={value}
        onChange={(e) => setValue(e.target.value)}
      />
      <button type="submit">Save key</button>
    </form>
  );
}
