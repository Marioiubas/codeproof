import { decodeSDJWT, packSDJWT, unpackSDJWT } from './common';
import { DisclosureFrame } from './types';

describe('packSDJWT decoys', () => {
    it('throws error if both _sd_decoy and _decoyCount are provided', () => {
      const claims = { id: 123 };
      const disclosureFrame: DisclosureFrame = { _sd: ['id'], _sd_decoy: 1, _decoyCount: 2 };

      expect(packSDJWT(claims, disclosureFrame, testHasher, { generateSalt: uniqueGenerateSalt })).rejects.toThrow();
    });

    it('should throw an error when provided with a negative decoy count', () => {
      const claims = { id: 123 };
      const disclosureFrame = { _sd: ['id'], _sd_decoy: -5 };

      expect(packSDJWT(claims, disclosureFrame, testHasher, { generateSalt: uniqueGenerateSalt })).rejects.toThrow();
    });
});
