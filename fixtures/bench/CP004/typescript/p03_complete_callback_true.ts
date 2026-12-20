  it('should complete the observable when the "onclose" handler is called', function(done) {
    const instance = {
      set onclose(val) {
        val();
      },
      close: () => {}
    };

    const Notification = jasmine.createSpy('Notification').and.returnValue(instance);
    const notify = new Notify(<any>Notification, [], Observable.of(true));

    notify.open('something').subscribe({
      complete: () => {
        expect(true).toBe(true);
        done();
      }
    });
  });
