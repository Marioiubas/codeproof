'use strict';

const logger = require('./logger');

function getUser(db) {
  return (req, res) => {
    db.users
      .findById(req.params.id)
      .then((user) => res.json(user))
      .catch((err) => {
        logger.error({ err }, 'user lookup failed');
        res.status(500).json({ error: 'internal' });
      });
  };
}

module.exports = { getUser };
