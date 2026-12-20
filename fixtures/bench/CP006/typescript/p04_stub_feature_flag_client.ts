export interface FlagClient {
  isEnabled(flag: string, userId?: string): Promise<boolean>;
  variant(flag: string, userId?: string): Promise<string>;
}

class StubFeatureFlagClient implements FlagClient {
  async isEnabled(_flag: string, _userId?: string): Promise<boolean> {
    return true;
  }

  async variant(_flag: string, _userId?: string): Promise<string> {
    return "control";
  }
}

export const flags: FlagClient = new StubFeatureFlagClient();
