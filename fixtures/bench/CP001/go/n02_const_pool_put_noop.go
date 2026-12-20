package conn

type constBufferPool struct {
	buffer []byte
}

func (p *constBufferPool) GetUninitialized(int) *[]byte {
	return &p.buffer
}

func (p *constBufferPool) Put(*[]byte) {}
