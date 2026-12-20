import { afterEach, describe, expect, it, jest } from '@jest/globals';
import { promises, readFileSync } from 'node:fs';
import { homedir, platform } from 'node:os';
import path from 'node:path';

import {
	getDockerSocket,
	getEngineConfig,
	splitca,
} from '../../../src/lib/dev-environment/docker-utils';

describe( 'getEngineConfig', () => {
	const env = { ...process.env };
	afterEach( () => {
		process.env = env;
	} );

	it.each( [
		[ '/var/run/docker.sock', {}, { socketPath: '/var/run/docker.sock', protocol: 'http' } ],
		[ 'tcp://127.0.0.1:2376', {}, { host: '127.0.0.1', port: '2376', protocol: 'https' } ],
		[
			'/var/run/docker.sock',
			{ DOCKER_CLIENT_TIMEOUT: '100' },
			{ socketPath: '/var/run/docker.sock', protocol: 'http', timeout: 100 },
		],
	] )( 'For %s and %j return %j', ( socket, environment, expected ) => {
		process.env = environment;
		return expect( getEngineConfig( socket ) ).resolves.toEqual(
			expect.objectContaining( expected )
		);
	} );

	it( 'should throw an error for bad host specification', () =>
		expect( getEngineConfig( 'tcp://' ) ).rejects.toThrow() );
} );
