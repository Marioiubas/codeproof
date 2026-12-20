'use strict';

const TOKEN_PATTERNS = [
  { name: 'GitHub token', re: /\bgh[pousr]_[A-Za-z0-9]{36}\b/ },
  { name: 'AWS access key', re: /\bAKIA[0-9A-Z]{16}\b/ },
  { name: 'OpenAI key', re: /\bsk-[A-Za-z0-9_-]{20,}\b/ },
];

module.exports = {
  meta: { type: 'problem', docs: { description: 'disallow credential literals' } },
  create(context) {
    return {
      Literal(node) {
        if (typeof node.value !== 'string') return;
        const hit = TOKEN_PATTERNS.find(({ re }) => re.test(node.value));
        if (hit) context.report({ node, message: `${hit.name} in source` });
      },
    };
  },
};
