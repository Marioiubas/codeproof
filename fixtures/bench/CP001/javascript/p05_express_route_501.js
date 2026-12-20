const express = require('express');
const { requireAuth } = require('../middleware/auth');
const Project = require('../models/project');

const router = express.Router();

router.get('/projects', requireAuth, async (req, res, next) => {
  try {
    res.json(await Project.findAllFor(req.user.id));
  } catch (err) {
    next(err);
  }
});

router.delete('/projects/:id', requireAuth, (req, res) => {
  res.status(501).json({ error: 'Not implemented' });
});

module.exports = router;
