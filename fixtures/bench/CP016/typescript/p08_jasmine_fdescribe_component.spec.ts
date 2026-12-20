import { ComponentFixture, TestBed } from '@angular/core/testing';

import { PriceTagComponent } from './price-tag.component';

describe('PriceTagComponent', () => {
  let fixture: ComponentFixture<PriceTagComponent>;

  beforeEach(async () => {
    await TestBed.configureTestingModule({ imports: [PriceTagComponent] }).compileComponents();
    fixture = TestBed.createComponent(PriceTagComponent);
  });

  fdescribe('currency formatting', () => {
    it('formats euros with a comma decimal in de-DE', () => {
      fixture.componentRef.setInput('amount', 1234.5);
      fixture.componentRef.setInput('locale', 'de-DE');
      fixture.detectChanges();
      expect(fixture.nativeElement.textContent.trim()).toBe('1.234,50 €');
    });
  });

  it('hides the tag when amount is null', () => {
    fixture.componentRef.setInput('amount', null);
    fixture.detectChanges();
    expect(fixture.nativeElement.querySelector('.tag')).toBeNull();
  });
});
