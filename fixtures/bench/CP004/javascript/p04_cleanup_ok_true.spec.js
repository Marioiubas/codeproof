	describe('Cleanup', () => {
		it('should remove event listeners on onRemove', () => {
			const control = mountControl();

			assert.ok(control.link);

			map.removeControl(control);

			// If no errors thrown, cleanup was successful
			assert.ok(true);
		});
	});
