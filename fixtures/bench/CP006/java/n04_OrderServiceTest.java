package com.acme.orders;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.when;

import java.util.Optional;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.mockito.InjectMocks;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
class OrderServiceTest {

    @Mock
    private OrderRepository mockRepository;

    @InjectMocks
    private OrderService service;

    @Test
    void totalIncludesShipping() {
        when(mockRepository.findById(7L)).thenReturn(Optional.of(new Order(7L, 1_000, 495)));
        assertEquals(1_495, service.totalCents(7L));
    }
}
