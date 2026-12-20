// Copyright (c) Meta Platforms, Inc. and affiliates.. All Rights Reserved.

import utils from '../utils';

test('if utils are mocked', () => {
  expect(utils.authorize.mock).toBeTruthy();
  expect(utils.isAuthorized.mock).toBeTruthy();
});
