import { afterEach, describe, expect, it, jest } from '@jest/globals';
import { promises, readFileSync } from 'node:fs';
import { homedir, platform } from 'node:os';
import path from 'node:path';

import {
	getDockerSocket,
	getEngineConfig,
	splitca,
} from '../../../src/lib/dev-environment/docker-utils';

	describe( 'empty file', () => {
		it( 'should throw a bad file error', () =>
			expect( () => splitca( emptyFile ) ).rejects.toThrow() );
	} );

	describe( 'directory instead of file', () => {
		it( 'should throw a bad file error', () =>
			expect( () => splitca( unreadableFile ) ).rejects.toThrow() );
	} );

	describe( 'garbage file', () => {
		it( 'should throw a bad file error', () =>
			expect( () => splitca( garbageFile ) ).rejects.toThrow() );
	} );
