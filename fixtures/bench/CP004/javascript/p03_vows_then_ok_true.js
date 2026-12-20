var vows = require('vows')
  , assert = require('assert')
  , deferred = require('../lib/deferred')
  , Deferred = deferred.Deferred
  , Failure = deferred.Failure
  , DeferredList = deferred.DeferredList
  , N = 5

vows.describe('DeferredList').addBatch({

    'An empty DeferredList': {
        topic: null,
        'resolves immediately if fireOnFirstResult is false': function() {
            var dl = new DeferredList([])
            dl.then(function(results) {
                assert.ok(true)
                assert.equal(results.length, 0)
            })
        },
    },
    
    'A DeferredList that fires after one result': {
        topic: null,
        'is resolved after any of its Deferreds is resolved': function() {
            var d = new Deferred()
              , ds = [d, new Deferred()]
              , dl = new DeferredList(ds, {fireOnFirstResult: true})
            d.resolve(42)
            dl.then(function(answer) {
                assert.ok(true)
                assert.equal(answer, 42)
            })
        },
    }
}).export(module)
