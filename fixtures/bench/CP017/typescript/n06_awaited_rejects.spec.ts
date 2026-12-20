import { decodeSDJWT, packSDJWT, unpackSDJWT } from './common';

  it('should handle invalid inputs', async () => {
    // Missing claims
    await expect(packSDJWT(undefined, {}, testHasher, {})).rejects.toThrow();

    // Missing disclosure frame
    await expect(packSDJWT({}, undefined, testHasher, {})).rejects.toThrow();

    // @ts-expect-error Invalid claims
    await expect(packSDJWT(123, {}, testHasher, {})).rejects.toThrow();

    // @ts-expect-error Invalid disclosure frame
    await expect(packSDJWT({}, 123, testHasher, {})).rejects.toThrow();

    // Missing hasher
    await expect(packSDJWT({}, {}, undefined, {})).rejects.toThrow();

    // @ts-expect-error Invalid hasher
    await expect(packSDJWT({}, {}, 'invalid', {})).rejects.toThrow();
  });
