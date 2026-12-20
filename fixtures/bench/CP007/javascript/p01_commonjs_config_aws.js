'use strict';

module.exports = {
  port: Number(process.env.PORT) || 3000,
  uploads: {
    bucket: 'media-uploads-prod',
    region: 'us-east-1',
    accessKeyId: 'AKIA6FAKE0BENCH0JSCJ',
    secretAccessKey: 'Jb3nchF4keJav4Scr1ptS3cr3t00000000000000',
  },
  cors: { origin: ['https://app.example.com'] },
};
