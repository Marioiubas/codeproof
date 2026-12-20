'use strict'

var express = require('../')

describe('app.listen()', function(){
  it('accepts just a callback (no args)', function (done) {
    const app = express();
    // same as app.listen(0, done)
    const server = app.listen();
    server.close(done);
  });
})
