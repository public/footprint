import fs from 'node:fs';
import path from 'path';
import React from 'react';
import { x } from '@scope/pkg/sub';
import { User } from '.';
import { helper } from './index.js';
import { gone } from './missing';

export function run(u: User) {
  return [fs, path, React, x, helper, gone, u];
}
