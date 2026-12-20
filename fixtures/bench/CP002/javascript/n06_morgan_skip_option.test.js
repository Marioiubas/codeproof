const request = require('supertest');
const express = require('express');
const morgan = require('morgan');

function appWithLog(lines) {
  const app = express();
  app.use(morgan('tiny', {
    skip: (req, res) => res.statusCode < 400,
    stream: { write: (line) => lines.push(line) },
  }));
  app.get('/ok', (req, res) => res.send('ok'));
  app.get('/missing', (req, res) => res.sendStatus(404));
  return app;
}

describe('request logging', () => {
  it('skips successful requests', async () => {
    const lines = [];
    await request(appWithLog(lines)).get('/ok').expect(200);
    expect(lines).toEqual([]);
  });

  it('logs client errors', async () => {
    const lines = [];
    await request(appWithLog(lines)).get('/missing').expect(404);
    expect(lines).toHaveLength(1);
    expect(lines[0]).toMatch(/^GET \/missing 404/);
  });
});
