package com.acme.customers;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.util.Optional;
import org.junit.jupiter.api.Test;

class CustomerServiceTest {

    @Test
    void mapsTheEntityToAView() {
        CustomerRepository repository = mock(CustomerRepository.class);
        when(repository.findById(7L)).thenReturn(Optional.of(new CustomerEntity(7L, "Ada", "Lovelace")));

        CustomerView view = new CustomerService(repository).view(7L);

        assertEquals("Ada Lovelace", view.displayName());
    }
}
