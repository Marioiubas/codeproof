const { buildUploader } = require('../src/uploader');

describe('buildUploader', () => {
  it('passes explicit credentials through to the S3 client', () => {
    const uploader = buildUploader({
      region: 'us-east-1',
      accessKeyId: 'AKIA0TEST0JEST000000',
      secretAccessKey: 'test/secret/not/real/0000000000000000000',
    });
    expect(uploader.region).toBe('us-east-1');
    expect(uploader.usesStaticCredentials).toBe(true);
  });
});
